use crate::commands::{Application, Intent};
use crate::discovery::{AppCatalog, Resolution};
use crate::registry::find_action;
use std::path::Path;

#[cfg(test)]
pub fn parse_command(input: &str, catalog: &AppCatalog) -> Option<Intent> {
    parse_command_with_catalog(input, || catalog.clone())
}

pub fn parse_command_with_catalog(
    input: &str,
    load_catalog: impl FnOnce() -> AppCatalog,
) -> Option<Intent> {
    let trimmed = input.trim();
    let normalized = trimmed.to_lowercase();

    let command_candidate = trimmed.trim_end_matches(['.', ',', '!', '?']);

    // Preserve existing fixed aliases.
    if let Some(spec) = find_action(command_candidate) {
        match spec.id {
            "open_notepad" => {
                return Some(Intent::LaunchApplication {
                    application: Application::Notepad,
                });
            }
            "open_explorer" => {
                return Some(Intent::LaunchApplication {
                    application: Application::Explorer,
                });
            }
            "open_calculator" => {
                return Some(Intent::LaunchApplication {
                    application: Application::Calculator,
                });
            }
            "open_last_folder" => {
                return Some(Intent::ReopenLastPath);
            }
            "help" => return Some(Intent::ShowHelp),
            "exit" => return Some(Intent::Shutdown),
            _ => {}
        }
    }

    // File search commands.
    let search_prefixes = [
        "search for files named ",
        "search for file named ",
        "search my files for ",
        "search files for ",
        "search for ",
        "find files named ",
        "find a file called ",
        "find file called ",
        "find files matching ",
        "find files for ",
        "find file ",
        "find files ",
        "find ",
        "locate file ",
        "locate ",
    ];

    for prefix in search_prefixes {
        if normalized.starts_with(prefix) {
            let query = trimmed[prefix.len()..].trim();

            if !query.is_empty() {
                let query = query.trim_matches(['"', '\'']).trim();

                if !query.is_empty() {
                    let pattern = if query.contains('*') || query.contains('?') {
                        query.to_string()
                    } else {
                        format!("*{query}*")
                    };

                    return Some(Intent::SearchFiles { query: pattern });
                }
            }
        }
    }

    // Explicit navigation prefixes always retain path semantics.
    for prefix in ["open folder ", "go to "] {
        if normalized.starts_with(prefix) {
            let path = trimmed[prefix.len()..].trim();
            return (!path.is_empty()).then(|| Intent::OpenPath {
                path: path.to_string(),
            });
        }
    }

    // Dynamic application commands are terminal when unresolved: they must not
    // be reinterpreted as paths. `open <path>` remains supported for explicit
    // path syntax and existing relative paths.
    for prefix in ["open ", "launch ", "start "] {
        if normalized.starts_with(prefix) {
            let query = trimmed
                .split_once(' ')
                .map(|(_, rest)| rest.trim())
                .unwrap_or("");
            if query.is_empty() {
                return None;
            }

            if prefix == "open " && (is_explicit_path(query) || Path::new(unquote(query)).exists())
            {
                return Some(Intent::OpenPath {
                    path: unquote(query).to_string(),
                });
            }

            return match load_catalog().resolve(query) {
                Resolution::Resolved(app) => Some(Intent::LaunchDiscoveredApp { app }),
                Resolution::Ambiguous(_) => None,
                Resolution::NotFound => None,
            };
        }
    }

    None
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
            ("find files named roadmap", "*roadmap*"),
            ("find a file called VoiceOperator", "*VoiceOperator*"),
            ("search my files for *.pdf", "*.pdf"),
        ] {
            match parse_command(command, &catalog) {
                Some(Intent::SearchFiles { query }) => {
                    assert_eq!(query, expected);
                }
                _ => panic!("File-search command was not parsed: {command}"),
            }
        }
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
    fn resolves_unique_partial_application_match() {
        let catalog = test_catalog();

        match parse_command("launch Visual Studio", &catalog) {
            Some(Intent::LaunchDiscoveredApp { app }) => {
                assert_eq!(app.name, "Visual Studio Code");
            }
            _ => panic!("Unique partial match was not resolved"),
        }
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
