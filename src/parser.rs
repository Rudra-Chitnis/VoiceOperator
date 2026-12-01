use crate::commands::{Application, Intent};
use crate::discovery::{AppCatalog, Resolution};
use crate::registry::find_action;

pub fn parse_command(input: &str, catalog: &AppCatalog) -> Option<Intent> {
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

    // All command pathways use the catalog resolver.
    if normalized.starts_with("open ")
        || normalized.starts_with("launch ")
        || normalized.starts_with("start ")
    {
        let query = trimmed
            .split_once(' ')
            .map(|(_, rest)| rest.trim())
            .unwrap_or("");
        if let Resolution::Resolved(app) = catalog.resolve(query) {
            return Some(Intent::LaunchDiscoveredApp { app });
        }
    }

    // Check folder/path commands.
    let prefixes = ["open folder ", "go to ", "open "];

    for prefix in prefixes {
        if normalized.starts_with(prefix) {
            let path = trimmed[prefix.len()..].trim();

            if !path.is_empty() {
                return Some(Intent::OpenPath {
                    path: path.to_string(),
                });
            }
        }
    }

    None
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
    fn rejects_unknown_commands() {
        let catalog = test_catalog();

        assert!(parse_command("do something random", &catalog).is_none());
    }
}
