use crate::discovery::AppCatalog;
use crate::interaction::RouteDisposition;

/// Local Rust command router retained under the historical module name.
/// Voice transcripts and typed requests now enter the same parser and safety
/// pipeline; no classifier result can directly authorize a fixed application.
pub struct IntentBridge;

impl IntentBridge {
    pub fn start() -> Result<Self, String> {
        Ok(Self)
    }

    pub fn classify_route(
        &mut self,
        text: &str,
        load_catalog: impl FnOnce() -> AppCatalog,
    ) -> Result<RouteDisposition, String> {
        let route = crate::parser::route_voice_command_with_catalog(text, load_catalog)
            .ok_or_else(|| {
                "The request did not contain a supported explicit command.".to_string()
            })?;
        let entity = match &route {
            RouteDisposition::Execute(crate::commands::Intent::LaunchDiscoveredApp { app }) => {
                app.name.as_str()
            }
            RouteDisposition::Execute(crate::commands::Intent::SearchFiles { query, .. }) => {
                query.as_str()
            }
            RouteDisposition::Execute(crate::commands::Intent::OpenPath { path }) => path.as_str(),
            RouteDisposition::Clarify(processed, _) => processed
                .request
                .entities()
                .first()
                .map(|entity| entity.raw_text())
                .unwrap_or("(none)"),
            RouteDisposition::Execute(_) | RouteDisposition::Reject(_) => "(none)",
        };
        let correction = if crate::parser::is_ambiguous_csv_asr(text) {
            "ambiguous CSV speech form; no correction applied"
        } else {
            "none"
        };
        println!(
            "Request trace: raw={text:?}; matching={:?}; entity={entity:?}; correction={correction}; decision={route:?}",
            crate::normalization::matching_view(text)
        );
        Ok(route)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{Application, Intent};
    use crate::discovery::{DiscoveredApp, LaunchType};

    fn catalog() -> AppCatalog {
        AppCatalog::from_apps(vec![
            DiscoveredApp {
                id: String::new(),
                canonical_name: String::new(),
                aliases: Vec::new(),
                launch_type: LaunchType::Executable,
                app_id: None,
                sources: Vec::new(),
                name: "Google Chrome".into(),
                target: "C:\\Apps\\chrome.exe".into(),
            },
            DiscoveredApp {
                id: String::new(),
                canonical_name: String::new(),
                aliases: vec!["Word".into()],
                launch_type: LaunchType::Executable,
                app_id: None,
                sources: Vec::new(),
                name: "Microsoft Word".into(),
                target: "C:\\Apps\\winword.exe".into(),
            },
        ])
    }

    fn route(text: &str) -> Result<RouteDisposition, String> {
        IntentBridge.classify_route(text, catalog)
    }

    #[test]
    fn fixed_app_launch_requires_the_actual_explicit_name() {
        assert!(matches!(
            route("Open Calculator"),
            Ok(RouteDisposition::Execute(Intent::LaunchApplication {
                application: Application::Calculator
            }))
        ));
        assert!(matches!(
            route("Open the Word document"),
            Ok(RouteDisposition::Execute(Intent::SearchFiles { extensions, .. }))
                if extensions == ["doc", "docx"]
        ));
        assert!(matches!(
            route("Open Word document named Frank"),
            Ok(RouteDisposition::Execute(Intent::SearchFiles { query, extensions }))
                if query == "*Frank*" && extensions == ["doc", "docx"]
        ));
        assert!(!matches!(
            route("Open, breathe"),
            Ok(RouteDisposition::Execute(_))
        ));
        assert!(route("Do not open Chrome").is_err());
        assert!(matches!(
            route("Open front dot dots"),
            Ok(RouteDisposition::Reject(_))
        ));
        let malformed_name_is_installed = AppCatalog::from_apps(vec![DiscoveredApp {
            id: String::new(),
            canonical_name: String::new(),
            aliases: Vec::new(),
            launch_type: LaunchType::Executable,
            app_id: None,
            sources: Vec::new(),
            name: "front dot dots".into(),
            target: "C:\\Apps\\unrelated.exe".into(),
        }]);
        assert!(matches!(
            IntentBridge.classify_route("Open front dot dots", || malformed_name_is_installed),
            Ok(RouteDisposition::Reject(_))
        ));
    }

    #[test]
    fn ordinary_application_names_use_the_dynamic_catalog() {
        assert!(
            matches!(route("Open Chrome"), Ok(RouteDisposition::Execute(Intent::LaunchDiscoveredApp { app })) if app.name == "Google Chrome"),
            "got: {:?}",
            route("Open Chrome")
        );
        assert!(matches!(
            route("Open Word"),
            Ok(RouteDisposition::Execute(Intent::LaunchDiscoveredApp { app }))
                if app.name == "Microsoft Word"
        ));
    }

    #[test]
    fn file_open_and_asr_examples_never_become_application_launches() {
        assert!(
            matches!(route("Open front.pdf"), Ok(RouteDisposition::Execute(Intent::SearchFiles { query, extensions })) if query == "*front.pdf*" && extensions == ["pdf"]),
            "got: {:?}",
            route("Open front.pdf")
        );
        assert!(matches!(
            route("Open Report.V2.PDF"),
            Ok(RouteDisposition::Execute(Intent::SearchFiles { query, extensions }))
                if query == "*Report.V2.PDF*" && extensions == ["pdf"]
        ));
        assert!(matches!(
            route("Open front dot p d f"),
            Ok(RouteDisposition::Execute(Intent::SearchFiles { query, extensions }))
                if query == "*front.pdf*" && extensions == ["pdf"]
        ));
        assert!(
            matches!(route("Find CSV finds"), Ok(RouteDisposition::Reject(message)) if message.contains("clarify"))
        );
        for text in ["Find CSV findings", "Find CS3 Fighting"] {
            assert!(
                matches!(route(text), Ok(RouteDisposition::Execute(Intent::SearchFiles { extensions, .. })) if extensions.is_empty()),
                "{text} must remain a literal filename search"
            );
        }
    }

    #[test]
    fn fixed_routes_do_not_wait_for_the_catalog() {
        let mut router = IntentBridge;
        assert!(matches!(
            router.classify_route("Open Notepad", || panic!(
                "fixed intent must not load catalog"
            )),
            Ok(RouteDisposition::Execute(Intent::LaunchApplication {
                application: Application::Notepad
            }))
        ));
    }
}
