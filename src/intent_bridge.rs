use crate::commands::{Application, Intent};
use crate::discovery::{AppCatalog, Resolution};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

const PYTHON_PATH: &str = r"D:\VoiceOperator\laya_test\.venv\Scripts\python.exe";

const BRIDGE_PATH: &str = r"D:\VoiceOperator\laya_test\laya-intent-router\bridge.py";

const BRIDGE_DIRECTORY: &str = r"D:\VoiceOperator\laya_test\laya-intent-router";

#[derive(Serialize)]
struct BridgeRequest {
    text: String,
}

#[derive(Deserialize, Debug)]
struct BridgeResponse {
    status: String,
    reason: String,
    intent: Option<String>,
    score: f64,
}

pub struct IntentBridge {
    _child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl IntentBridge {
    pub fn start() -> Result<Self, String> {
        let mut child = Command::new(PYTHON_PATH)
            .arg(BRIDGE_PATH)
            .current_dir(BRIDGE_DIRECTORY)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| format!("Failed to start Python bridge: {e}"))?;

        let stdin = child
            .stdin
            .take()
            .ok_or("Failed to connect to Python bridge stdin")?;

        let stdout = child
            .stdout
            .take()
            .ok_or("Failed to connect to Python bridge stdout")?;

        Ok(Self {
            _child: child,
            stdin,
            stdout: BufReader::new(stdout),
        })
    }

    pub fn classify(
        &mut self,
        text: &str,
        load_catalog: impl FnOnce() -> AppCatalog,
    ) -> Result<Option<Intent>, String> {
        let request = BridgeRequest {
            text: text.to_string(),
        };

        let json = serde_json::to_string(&request)
            .map_err(|e| format!("Failed to serialize request: {e}"))?;

        writeln!(self.stdin, "{json}")
            .map_err(|e| format!("Failed to send command to bridge: {e}"))?;

        self.stdin
            .flush()
            .map_err(|e| format!("Failed to flush bridge input: {e}"))?;

        let mut response_line = String::new();

        self.stdout
            .read_line(&mut response_line)
            .map_err(|e| format!("Failed to read bridge response: {e}"))?;

        if response_line.trim().is_empty() {
            return Err("Python bridge returned an empty response.".to_string());
        }

        let response: BridgeResponse = serde_json::from_str(&response_line)
            .map_err(|e| format!("Invalid bridge response: {e}"))?;

        println!(
            "Router status: {} | reason: {} | score: {:.3}",
            response.status, response.reason, response.score
        );

        response_to_intent(text, response, load_catalog)
    }
}

fn response_to_intent(
    text: &str,
    response: BridgeResponse,
    load_catalog: impl FnOnce() -> AppCatalog,
) -> Result<Option<Intent>, String> {
    if response.status != "approved" {
        return Ok(None);
    }

    let intent_id = response
        .intent
        .ok_or("Bridge approved a command without an intent")?;

    match intent_id.as_str() {
        "open_notepad" => Ok(Some(Intent::LaunchApplication {
            application: Application::Notepad,
        })),

        "open_explorer" => Ok(Some(Intent::LaunchApplication {
            application: Application::Explorer,
        })),

        "open_calculator" => Ok(Some(Intent::LaunchApplication {
            application: Application::Calculator,
        })),

        "open_last_folder" => Ok(Some(Intent::ReopenLastPath)),

        "help" => Ok(Some(Intent::ShowHelp)),

        "exit" => Ok(Some(Intent::Shutdown)),

        "launch_application" => resolve_application(text, &load_catalog()),

        "search_files" => {
            let query = extract_file_search_query(text);

            if query.is_empty() {
                println!("No file search query was provided.");
                return Ok(None);
            }

            Ok(Some(Intent::SearchFiles { query }))
        }

        _ => Err(format!("Unknown intent received from bridge: {intent_id}")),
    }
}

// --------------------------------------------------
// File search query extraction
// --------------------------------------------------

fn extract_file_search_query(text: &str) -> String {
    let mut query = text.trim().to_string();

    let prefixes = [
        "please ",
        "can you ",
        "could you ",
        "would you ",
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
        "find a file ",
        "find the file ",
        "find ",
        "locate file ",
        "locate the file ",
        "locate ",
    ];

    loop {
        let lower = query.to_lowercase();
        let mut changed = false;

        for prefix in prefixes {
            if lower.starts_with(prefix) {
                query = query[prefix.len()..].trim().to_string();
                changed = true;
                break;
            }
        }

        if !changed {
            break;
        }
    }

    query = query
        .trim_matches(|c: char| c == '"' || c == '\'' || c == '`')
        .trim()
        .to_string();

    // Remove trailing sentence punctuation.
    query = query
        .trim_end_matches(|c: char| c == '.' || c == ',' || c == '!' || c == '?')
        .trim()
        .to_string();

    // Convert spoken "dot" into a period.
    query = query.replace(" dot ", ".");

    // Normalize common extensions spelled out by speech recognition.
    let spoken_extensions = [
        ("d o c x", "docx"),
        ("d o c", "doc"),
        ("p d f", "pdf"),
        ("x l s x", "xlsx"),
        ("x l s", "xls"),
        ("p p t x", "pptx"),
        ("p p t", "ppt"),
        ("t x t", "txt"),
        ("c s v", "csv"),
        ("j p g", "jpg"),
        ("p n g", "png"),
    ];

    for (spoken, written) in spoken_extensions {
        query = query.replace(spoken, written);
    }

    let lower = query.to_lowercase();

    // Interpret common spoken file-type searches.
    if lower == "pdf files" || lower == "pdf file" {
        return "*.pdf".to_string();
    }

    if lower == "word files" || lower == "word documents" {
        return "*.doc*".to_string();
    }

    if lower == "excel files" || lower == "excel documents" {
        return "*.xls*".to_string();
    }

    if lower == "powerpoint files" || lower == "powerpoint documents" {
        return "*.ppt*".to_string();
    }

    if query.is_empty() {
        return query;
    }

    if query.contains('*') || query.contains('?') {
        query
    } else {
        format!("*{query}*")
    }
}

// --------------------------------------------------
// Dynamic application resolution
// --------------------------------------------------

fn extract_application_query(text: &str) -> String {
    let mut query = text.trim().to_string();

    let prefixes = [
        "please ",
        "can you ",
        "could you ",
        "would you ",
        "open ",
        "launch ",
        "start ",
    ];

    loop {
        let lower = query.to_lowercase();
        let mut changed = false;

        for prefix in prefixes {
            if lower.starts_with(prefix) {
                query = query[prefix.len()..].trim().to_string();
                changed = true;
                break;
            }
        }

        if !changed {
            break;
        }
    }

    query = query
        .trim_matches(|c: char| c == '"' || c == '\'' || c == '`')
        .trim()
        .to_string();

    query
}

fn resolve_application(text: &str, catalog: &AppCatalog) -> Result<Option<Intent>, String> {
    let query = extract_application_query(text);
    if query.is_empty() {
        return Ok(None);
    }
    match catalog.resolve(&query) {
        Resolution::Resolved(app) => {
            println!("Resolved application: {}", app.name);
            Ok(Some(Intent::LaunchDiscoveredApp { app }))
        }
        Resolution::Ambiguous(apps) => {
            println!("Application match is ambiguous for '{query}':");
            for app in apps {
                println!("  - {}", app.name);
            }
            Ok(None)
        }
        Resolution::NotFound => {
            println!("No installed application matched: {query}");
            Ok(None)
        }
    }
}

impl Drop for IntentBridge {
    fn drop(&mut self) {
        let _ = self._child.kill();
        let _ = self._child.wait();
    }
}

// --------------------------------------------------
// Tests
// --------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discovery::DiscoveredApp;

    fn sample_catalog() -> AppCatalog {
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
            DiscoveredApp {
                id: String::new(),
                canonical_name: String::new(),
                aliases: Vec::new(),
                launch_type: crate::discovery::LaunchType::Executable,
                app_id: None,
                sources: Vec::new(),
                name: "Steam".into(),
                target: "steam.exe".into(),
            },
        ])
    }

    fn approved_response(intent: &str) -> BridgeResponse {
        BridgeResponse {
            status: "approved".into(),
            reason: "test".into(),
            intent: Some(intent.into()),
            score: 1.0,
        }
    }

    #[test]
    fn fixed_and_file_intents_do_not_load_application_catalog() {
        for intent in [
            "help",
            "exit",
            "open_notepad",
            "open_explorer",
            "open_calculator",
        ] {
            assert!(
                response_to_intent("help", approved_response(intent), || {
                    panic!("{intent} must not wait for app discovery")
                })
                .is_ok()
            );
        }
        assert!(matches!(
            response_to_intent("Find roadmap", approved_response("search_files"), || {
                panic!("file search must not wait for app discovery")
            }),
            Ok(Some(Intent::SearchFiles { .. }))
        ));
    }

    #[test]
    fn semantic_application_intent_loads_catalog_lazily() {
        let mut loaded = false;
        let result = response_to_intent(
            "Open Google Chrome",
            approved_response("launch_application"),
            || {
                loaded = true;
                sample_catalog()
            },
        )
        .unwrap();
        assert!(loaded);
        assert!(
            matches!(result, Some(Intent::LaunchDiscoveredApp { app }) if app.name == "Google Chrome")
        );
    }

    #[test]
    fn extracts_application_name() {
        assert_eq!(
            extract_application_query("Open Google Chrome"),
            "Google Chrome"
        );

        assert_eq!(extract_application_query("Please open Steam"), "Steam");

        assert_eq!(
            extract_application_query("Can you launch Notepad"),
            "Notepad"
        );
    }

    #[test]
    fn resolves_exact_application_match() {
        let catalog = sample_catalog();

        match resolve_application("Open Google Chrome", &catalog).unwrap() {
            Some(Intent::LaunchDiscoveredApp { app }) => {
                assert_eq!(app.name, "Google Chrome");
                assert_eq!(app.target, "chrome.exe");
            }
            _ => panic!("Expected Google Chrome to resolve"),
        }
    }

    #[test]
    fn resolves_unique_partial_match() {
        let catalog = sample_catalog();

        match resolve_application("Launch Steam", &catalog).unwrap() {
            Some(Intent::LaunchDiscoveredApp { app }) => {
                assert_eq!(app.name, "Steam");
                assert_eq!(app.target, "steam.exe");
            }
            _ => panic!("Expected Steam to resolve"),
        }
    }

    #[test]
    fn rejects_ambiguous_partial_match() {
        let catalog = sample_catalog();

        let result = resolve_application("Open Google Chrome", &catalog).unwrap();

        // Google Chrome is an exact match, so it should resolve
        // rather than being considered ambiguous.
        assert!(result.is_some());

        let result = resolve_application("Open Google", &catalog).unwrap();

        assert!(result.is_none());
    }

    #[test]
    fn rejects_unknown_application() {
        let catalog = sample_catalog();

        let result =
            resolve_application("Open an application that does not exist", &catalog).unwrap();

        assert!(result.is_none());
    }

    #[test]
    fn rejects_empty_application_query() {
        let catalog = sample_catalog();

        let result = resolve_application("Open", &catalog).unwrap();

        assert!(result.is_none());
    }

    #[test]
    fn extracts_file_search_query() {
        assert_eq!(
            extract_file_search_query("Find a file called VoiceOperator roadmap"),
            "*VoiceOperator roadmap*"
        );

        assert_eq!(
            extract_file_search_query("Search my files for roadmap"),
            "*roadmap*"
        );

        assert_eq!(
            extract_file_search_query("Search my files for roadmap."),
            "*roadmap*"
        );

        assert_eq!(extract_file_search_query("Find PDF files"), "*.pdf");

        assert_eq!(
            extract_file_search_query("Search my files for *.pdf"),
            "*.pdf"
        );

        assert_eq!(
            extract_file_search_query("Locate file report.docx"),
            "*report.docx*"
        );

        assert_eq!(
            extract_file_search_query("Locate file report dot docs"),
            "*report.docs*"
        );

        assert_eq!(
            extract_file_search_query("Find the file report dot d o c x"),
            "*report.docx*"
        );

        assert_eq!(
            extract_file_search_query("Find a file called notes dot p d f"),
            "*notes.pdf*"
        );
    }
}
