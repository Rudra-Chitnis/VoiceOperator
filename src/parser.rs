use crate::commands::{Application, Intent};
use crate::discovery::AppCatalog;
use crate::interaction::RouteDisposition;
use crate::normalization::{EntityKind, RequestAction};
use crate::registry::find_action;
use crate::request_processing::{
    ProcessingOutcome, RequestSource, fuzzy_suggestion_message, has_application_request_prefix,
    has_file_search_request_prefix, process_application_request, process_explicit_path,
    process_file_search_request, process_open_file_request,
};
use std::path::Path;

#[cfg(test)]
pub fn parse_command(input: &str, catalog: &AppCatalog) -> Option<Intent> {
    parse_command_with_catalog(input, || catalog.clone())
}

#[cfg(test)]
pub fn parse_command_with_catalog(
    input: &str,
    load_catalog: impl FnOnce() -> AppCatalog,
) -> Option<Intent> {
    match route_typed_command_with_catalog(input, load_catalog)? {
        RouteDisposition::Execute(intent) => Some(intent),
        RouteDisposition::Clarify(_, _) | RouteDisposition::Reject(_) => None,
    }
}

pub fn route_typed_command_with_catalog(
    input: &str,
    load_catalog: impl FnOnce() -> AppCatalog,
) -> Option<RouteDisposition> {
    route_command_with_catalog(input, RequestSource::Typed, load_catalog)
}

pub fn route_voice_command_with_catalog(
    input: &str,
    load_catalog: impl FnOnce() -> AppCatalog,
) -> Option<RouteDisposition> {
    route_command_with_catalog(input, RequestSource::Voice, load_catalog)
}

fn route_command_with_catalog(
    input: &str,
    source: RequestSource,
    load_catalog: impl FnOnce() -> AppCatalog,
) -> Option<RouteDisposition> {
    let trimmed = input.trim();
    let command_candidate = trimmed.trim_end_matches(['.', ',', '!', '?']);

    if source == RequestSource::Voice && is_ambiguous_csv_asr(command_candidate) {
        return Some(RouteDisposition::Reject(
            "Did you mean to find CSV files? Please clarify by saying 'Find CSV files' or give a filename.".into(),
        ));
    }
    if is_malformed_spoken_dot_open(command_candidate) {
        return Some(RouteDisposition::Reject(
            "That spoken filename ending is malformed. Please repeat the filename or search for it.".into(),
        ));
    }

    // Preserve existing fixed aliases.
    if let Some(spec) = find_action(command_candidate) {
        match spec.id {
            "open_notepad" => {
                return Some(RouteDisposition::Execute(Intent::LaunchApplication {
                    application: Application::Notepad,
                }));
            }
            "open_explorer" => {
                return Some(RouteDisposition::Execute(Intent::LaunchApplication {
                    application: Application::Explorer,
                }));
            }
            "open_calculator" => {
                return Some(RouteDisposition::Execute(Intent::LaunchApplication {
                    application: Application::Calculator,
                }));
            }
            "open_last_folder" => {
                return Some(RouteDisposition::Execute(Intent::ReopenLastPath));
            }
            "help" => return Some(RouteDisposition::Execute(Intent::ShowHelp)),
            "exit" => return Some(RouteDisposition::Execute(Intent::Shutdown)),
            _ => {}
        }
    }

    // File-search command recognition remains typed-input-specific. Shared
    // processing extracts entities and preserves the raw query for execution.
    if has_file_search_request_prefix(input) {
        if let Ok(Some(processed)) = process_file_search_request(input, source) {
            if let ProcessingOutcome::FileSearch { query, extensions } = processed.outcome {
                return Some(RouteDisposition::Execute(Intent::SearchFiles {
                    query,
                    extensions,
                }));
            }
        }
    }

    // Explicit navigation prefixes always retain path semantics.
    for prefix in ["open folder ", "go to "] {
        if trimmed
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
        {
            let processed =
                process_explicit_path(input, prefix, RequestAction::OpenPath).ok()??;
            let path = processed
                .request
                .entities()
                .iter()
                .find(|entity| {
                    matches!(
                        entity.kind(),
                        EntityKind::FileSystemPath | EntityKind::FolderPath
                    )
                })?
                .raw_text()
                .to_string();
            return Some(RouteDisposition::Execute(Intent::OpenPath { path }));
        }
    }

    // Explicit open-path forms retain path semantics before app resolution.
    const OPEN_PATH_PREFIXES: &[&str] = &[
        "open ",
        "please open ",
        "can you open ",
        "could you open ",
        "would you open ",
        "i want you to open ",
        "i want to open ",
        "i would like to open ",
        "i'd like to open ",
    ];
    if let Some(prefix) = OPEN_PATH_PREFIXES.iter().copied().find(|prefix| {
        trimmed
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    }) {
        if let Ok(Some(path_request)) =
            process_explicit_path(input, prefix, RequestAction::OpenPath)
        {
            if let Some(path_entity) = path_request.request.entities().iter().find(|entity| {
                matches!(
                    entity.kind(),
                    EntityKind::FileSystemPath | EntityKind::FolderPath
                )
            }) {
                let query = path_entity.raw_text();
                if is_explicit_path(query) || Path::new(unquote(query)).exists() {
                    return Some(RouteDisposition::Execute(Intent::OpenPath {
                        path: unquote(query).to_string(),
                    }));
                }
            }
        }
    }

    // Explicit open of a supported filename or file-type/name phrase becomes
    // a file search only after explicit path handling above has had precedence.
    if let Ok(Some(processed)) = process_open_file_request(input, source) {
        if let ProcessingOutcome::FileSearch { query, extensions } = processed.outcome {
            return Some(RouteDisposition::Execute(Intent::SearchFiles {
                query,
                extensions,
            }));
        }
    }

    // Dynamic application commands are terminal when unresolved: they must not
    // be reinterpreted as paths.
    if has_application_request_prefix(input, source) {
        let app_request = process_application_request(input, source, load_catalog).ok()?;
        if app_request.request.entities().is_empty() {
            return None;
        }
        return match &app_request.outcome {
            ProcessingOutcome::ApplicationResolved(candidate) => {
                Some(RouteDisposition::Execute(Intent::LaunchDiscoveredApp {
                    app: candidate.app.clone(),
                }))
            }
            ProcessingOutcome::ApplicationNeedsClarification(_) => {
                Some(RouteDisposition::Clarify(app_request, source))
            }
            ProcessingOutcome::ApplicationSuggestions(resolution) => Some(
                RouteDisposition::Reject(fuzzy_suggestion_message(resolution)),
            ),
            ProcessingOutcome::ApplicationNotFound => Some(RouteDisposition::Reject(
                "No installed application matched that name.".into(),
            )),
            _ => Some(RouteDisposition::Reject(
                "Application request could not be resolved.".into(),
            )),
        };
    }

    None
}

pub(crate) fn is_ambiguous_csv_asr(input: &str) -> bool {
    let normalized = input
        .trim_end_matches(['.', ',', '!', '?'])
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    matches!(
        normalized.as_str(),
        "find csv finds"
            | "please find csv finds"
            | "can you find csv finds"
            | "could you find csv finds"
    )
}

fn is_malformed_spoken_dot_open(input: &str) -> bool {
    let normalized = crate::normalization::matching_view(input);
    normalized.contains("open ") && normalized.ends_with(" dot dots")
}

fn unquote(value: &str) -> &str {
    value.trim().trim_matches(['"', '\'', '`']).trim()
}

fn is_explicit_path(value: &str) -> bool {
    let value = unquote(value);
    let bytes = value.as_bytes();
    value.starts_with('\\')
        || value.starts_with('/')
        || value.starts_with("./")
        || value.starts_with(".\\")
        || value.starts_with("../")
        || value.starts_with("..\\")
        || value.contains('/')
        || value.contains('\\')
        || (bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'/' | b'\\'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{Application, Intent};
    use crate::discovery::{AppCatalog, DiscoveredApp};

    fn test_catalog() -> AppCatalog {
        AppCatalog::from_apps(vec![
            DiscoveredApp {
                id: String::new(),
                canonical_name: String::new(),
                aliases: Vec::new(),
                launch_type: crate::discovery::LaunchType::Executable,
                app_id: None,
                sources: Vec::new(),
                name: "Notepad".into(),
                target: "notepad.exe".into(),
            },
            DiscoveredApp {
                id: String::new(),
                canonical_name: String::new(),
                aliases: Vec::new(),
                launch_type: crate::discovery::LaunchType::Executable,
                app_id: None,
                sources: Vec::new(),
                name: "Visual Studio Code".into(),
                target: "code.exe".into(),
            },
            DiscoveredApp {
                id: String::new(),
                canonical_name: String::new(),
                aliases: Vec::new(),
                launch_type: crate::discovery::LaunchType::Executable,
                app_id: None,
                sources: Vec::new(),
                name: "Google Chrome".into(),
                target: "chrome.exe".into(),
            },
            DiscoveredApp {
                id: String::new(),
                canonical_name: String::new(),
                aliases: Vec::new(),
                launch_type: crate::discovery::LaunchType::Executable,
                app_id: None,
                sources: Vec::new(),
                name: "Google Chrome Beta".into(),
                target: "chrome-beta.exe".into(),
            },
        ])
    }

    #[test]
    fn parses_file_search_commands() {
        let catalog = test_catalog();

        for (command, expected) in [
            ("search for roadmap", "*roadmap*"),
            ("search for report.pdf", "*report.pdf*"),
            ("find report dot d o c x", "*report.docx*"),
            ("find budget_v2 (final).xlsx", "*budget_v2 (final).xlsx*"),
            ("find files named roadmap", "*roadmap*"),
            ("find a file called VoiceOperator", "*VoiceOperator*"),
            ("search my files for *.pdf", "*.pdf"),
        ] {
            match parse_command(command, &catalog) {
                Some(Intent::SearchFiles { query, .. }) => {
                    assert_eq!(query, expected);
                }
                _ => panic!("File-search command was not parsed: {command}"),
            }
        }
    }

    #[test]
    fn voice_asr_docs_variant_is_routed_to_a_word_document_search() {
        let catalog = test_catalog();
        assert!(matches!(
            route_voice_command_with_catalog("Find front dot docs", || catalog.clone()),
            Some(RouteDisposition::Execute(Intent::SearchFiles { query, extensions }))
                if query == "*front*" && extensions == vec!["doc", "docx"]
        ));
    }

    #[test]
    fn polite_typed_requests_use_shared_application_and_file_extraction() {
        let catalog = test_catalog();
        assert!(matches!(
            parse_command("Could you open Visual Studio Code", &catalog),
            Some(Intent::LaunchDiscoveredApp { app }) if app.name == "Visual Studio Code"
        ));
        assert!(matches!(
            parse_command("Could you show me all PDF files", &catalog),
            Some(Intent::SearchFiles { query, extensions })
                if query == "*.pdf" && extensions == vec!["pdf"]
        ));

        let current = std::env::current_dir().unwrap();
        let command = format!("Please open \"{}\"", current.display());
        assert!(matches!(
            parse_command(&command, &catalog),
            Some(Intent::OpenPath { path }) if path == current.to_string_lossy()
        ));
    }

    #[test]
    fn parses_notepad_aliases() {
        let catalog = test_catalog();

        for command in [
            "open notepad",
            "start notepad",
            "launch notepad",
            "OPEN NOTEPAD",
            "  open notepad  ",
        ] {
            assert!(matches!(
                parse_command(command, &catalog),
                Some(Intent::LaunchApplication {
                    application: Application::Notepad
                })
            ));
        }
    }

    #[test]
    fn parses_calculator() {
        let catalog = test_catalog();

        assert!(matches!(
            parse_command("open calculator", &catalog),
            Some(Intent::LaunchApplication {
                application: Application::Calculator
            })
        ));
    }

    #[test]
    fn parses_explorer() {
        let catalog = test_catalog();

        assert!(matches!(
            parse_command("open explorer", &catalog),
            Some(Intent::LaunchApplication {
                application: Application::Explorer
            })
        ));
    }

    #[test]
    fn parses_folder_paths() {
        let catalog = test_catalog();

        match parse_command("go to D:\\VoiceOperator", &catalog) {
            Some(Intent::OpenPath { path }) => {
                assert_eq!(path, "D:\\VoiceOperator");
            }
            _ => panic!("Folder path was not parsed correctly"),
        }
    }

    #[test]
    fn parses_open_folder_command() {
        let catalog = test_catalog();

        match parse_command("OPEN FOLDER D:\\VoiceOperator", &catalog) {
            Some(Intent::OpenPath { path }) => {
                assert_eq!(path, "D:\\VoiceOperator");
            }
            _ => panic!("Open folder command was not parsed correctly"),
        }
    }

    #[test]
    fn parses_help() {
        let catalog = test_catalog();

        assert!(matches!(
            parse_command("help", &catalog),
            Some(Intent::ShowHelp)
        ));
    }

    #[test]
    fn parses_shutdown_aliases() {
        let catalog = test_catalog();

        for command in ["exit", "quit", "stop"] {
            assert!(matches!(
                parse_command(command, &catalog),
                Some(Intent::Shutdown)
            ));
        }
    }

    #[test]
    fn resolves_discovered_application() {
        let catalog = test_catalog();

        match parse_command("open Visual Studio Code", &catalog) {
            Some(Intent::LaunchDiscoveredApp { app }) => {
                assert_eq!(app.name, "Visual Studio Code");
                assert_eq!(app.target, "code.exe");
            }
            _ => panic!("Discovered application was not resolved"),
        }
    }

    #[test]
    fn unique_prefix_requires_clarification_before_launch() {
        let catalog = test_catalog();

        assert!(parse_command("launch Visual Studio", &catalog).is_none());
        assert!(matches!(
            route_typed_command_with_catalog("launch Visual Studio", || catalog.clone()),
            Some(RouteDisposition::Clarify(_, RequestSource::Typed))
        ));
    }

    #[test]
    fn application_requests_do_not_fall_through_to_path_opening() {
        let catalog = test_catalog();
        for command in [
            "open an unknown application",
            "launch something that doesn't exist",
            "open Google",
            "open Chrome Betamax",
        ] {
            assert!(parse_command(command, &catalog).is_none(), "{command}");
        }
    }

    #[test]
    fn explicit_open_path_and_folder_aliases_keep_path_semantics() {
        let catalog = test_catalog();
        for command in [
            "open D:\\VoiceOperator\\missing-folder",
            "open folder D:\\VoiceOperator\\missing-folder",
            "go to D:\\VoiceOperator\\missing-folder",
        ] {
            assert!(
                matches!(
                    parse_command(command, &catalog),
                    Some(Intent::OpenPath { .. })
                ),
                "{command}"
            );
        }
        let current = std::env::current_dir().unwrap();
        let command = format!("open \"{}\"", current.display());
        assert!(matches!(
            parse_command(&command, &catalog),
            Some(Intent::OpenPath { .. })
        ));
    }

    #[test]
    fn catalog_loading_is_lazy_for_non_application_commands() {
        assert!(matches!(
            parse_command_with_catalog("help", || panic!("help must not wait for discovery")),
            Some(Intent::ShowHelp)
        ));
        assert!(matches!(
            parse_command_with_catalog("search for roadmap", || panic!(
                "file search must not wait"
            )),
            Some(Intent::SearchFiles { .. })
        ));
        assert!(matches!(
            parse_command_with_catalog("open notepad", || panic!("fixed command must not wait")),
            Some(Intent::LaunchApplication {
                application: Application::Notepad
            })
        ));
        assert!(matches!(
            parse_command_with_catalog("open D:\\VoiceOperator", || panic!(
                "path command must not wait"
            )),
            Some(Intent::OpenPath { .. })
        ));
        assert!(
            parse_command_with_catalog("open ", || panic!(
                "missing app entity must not wait for discovery"
            ))
            .is_none()
        );
    }

    #[test]
    fn dynamic_application_command_loads_catalog_when_needed() {
        let mut loaded = false;
        let intent = parse_command_with_catalog("open Chrome", || {
            loaded = true;
            test_catalog()
        });
        assert!(loaded);
        assert!(matches!(intent, Some(Intent::LaunchDiscoveredApp { .. })));
    }

    #[test]
    fn rejects_unknown_commands() {
        let catalog = test_catalog();

        assert!(parse_command("do something random", &catalog).is_none());
    }
}
