use crate::commands::Intent;
use crate::discovery::{AppCatalog, DiscoveredApp, MatchCandidate, canonical_name};
use crate::file_search::{FileSearchPage, FileSearchResult};
use crate::request_processing::{ProcessedRequest, ProcessingOutcome, RequestSource};

#[derive(Debug)]
pub enum RouteDisposition {
    Execute(Intent),
    Clarify(ProcessedRequest, RequestSource),
    Reject(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingApplicationChoice {
    pub request: ProcessedRequest,
    pub source: RequestSource,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingFileResults {
    pub query: String,
    pub extensions: Vec<String>,
    pub page: FileSearchPage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingInteraction {
    Application(PendingApplicationChoice),
    FileResults(PendingFileResults),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingReply {
    SelectedApplication(MatchCandidate),
    SelectedFile(FileSearchResult),
    Cancelled,
    Invalid,
}

#[derive(Debug, Default)]
pub struct InteractionController {
    pending: Option<PendingInteraction>,
}

impl InteractionController {
    pub fn pending(&self) -> Option<&PendingInteraction> {
        self.pending.as_ref()
    }

    pub fn replace(&mut self, pending: Option<PendingInteraction>) {
        self.pending = pending;
    }

    pub fn clear(&mut self) {
        self.pending = None;
    }

    pub fn reply(&self, input: &str) -> Option<PendingReply> {
        self.pending.as_ref().map(|pending| pending.reply(input))
    }
}

impl PendingInteraction {
    pub fn application(request: ProcessedRequest, source: RequestSource) -> Option<Self> {
        matches!(
            request.outcome,
            ProcessingOutcome::ApplicationNeedsClarification(_)
        )
        .then_some(Self::Application(PendingApplicationChoice {
            request,
            source,
        }))
    }

    pub fn file_results(
        query: String,
        extensions: Vec<String>,
        page: FileSearchPage,
    ) -> Option<Self> {
        (!page.results.is_empty()).then_some(Self::FileResults(PendingFileResults {
            query,
            extensions,
            page,
        }))
    }

    pub fn candidates(&self) -> &[MatchCandidate] {
        match self {
            Self::Application(pending) => match &pending.request.outcome {
                ProcessingOutcome::ApplicationNeedsClarification(resolution) => {
                    &resolution.candidates
                }
                _ => &[],
            },
            Self::FileResults(_) => &[],
        }
    }

    pub fn present(&self) {
        match self {
            Self::Application(pending) => {
                let candidates = self.candidates();
                let entity = pending.request.request.entities().first();
                if let Some(entity) = entity {
                    println!(
                        "Which application did you mean for ‘{}’?",
                        entity.raw_text()
                    );
                } else {
                    println!("Which application did you mean?");
                }
                for (index, candidate) in candidates.iter().enumerate() {
                    let duplicate_name = candidates
                        .iter()
                        .filter(|other| other.app.name.eq_ignore_ascii_case(&candidate.app.name))
                        .count()
                        > 1;
                    if duplicate_name {
                        println!(
                            "{}. {} — {}",
                            index + 1,
                            candidate.app.name,
                            candidate.app.target
                        );
                    } else {
                        println!("{}. {}", index + 1, candidate.app.name);
                    }
                }
                println!("Say or type the number or full application name, or 'cancel'.");
            }
            Self::FileResults(pending) => {
                crate::file_search::print_results(&pending.page, &pending.query);
            }
        }
    }

    pub fn reply(&self, input: &str) -> PendingReply {
        let normalized = normalize_reply(input);
        if matches!(
            normalized.as_str(),
            "cancel" | "cancel that" | "never mind" | "nevermind" | "forget it"
        ) {
            return PendingReply::Cancelled;
        }

        match self {
            Self::Application(_) => {
                let candidates = self.candidates();
                if let Some(index) = parse_number_reply(&normalized, candidates.len()) {
                    return PendingReply::SelectedApplication(candidates[index].clone());
                }
                let name = normalized
                    .strip_prefix("the application ")
                    .unwrap_or(&normalized);
                let key = canonical_name(name);
                let matches: Vec<_> = candidates
                    .iter()
                    .filter(|candidate| canonical_name(&candidate.app.name) == key)
                    .collect();
                if matches.len() == 1 {
                    PendingReply::SelectedApplication(matches[0].clone())
                } else {
                    PendingReply::Invalid
                }
            }
            Self::FileResults(pending) => {
                let file_reply = normalized
                    .strip_prefix("open ")
                    .or_else(|| normalized.strip_prefix("open the "))
                    .unwrap_or(&normalized)
                    .trim();
                if let Some(index) = parse_number_reply(file_reply, pending.page.results.len()) {
                    return PendingReply::SelectedFile(pending.page.results[index].clone());
                }
                let matches: Vec<_> = pending
                    .page
                    .results
                    .iter()
                    .filter(|result| result.name.eq_ignore_ascii_case(file_reply))
                    .collect();
                if matches.len() == 1 {
                    PendingReply::SelectedFile(matches[0].clone())
                } else {
                    PendingReply::Invalid
                }
            }
        }
    }
}

pub fn validate_application_candidate(
    candidate: &MatchCandidate,
    catalog: &AppCatalog,
) -> Result<DiscoveredApp, String> {
    if matches!(
        candidate.evidence.mechanism,
        crate::discovery::MatchMechanism::Prefix | crate::discovery::MatchMechanism::Fuzzy
    ) {
        return Err("A prefix or fuzzy match cannot authorize application launch".into());
    }
    let identity = candidate.app.id.as_str();
    let mut matches = catalog.apps.iter().filter(|app| {
        app.id == identity
            && app.target.eq_ignore_ascii_case(&candidate.app.target)
            && app.launch_type == candidate.app.launch_type
            && app.app_id == candidate.app.app_id
    });
    let app = matches.next().ok_or_else(|| {
        "The selected application is no longer in the current catalog".to_string()
    })?;
    if matches.next().is_some() {
        return Err("The selected application identity is not unique".into());
    }
    crate::discovery::validate_launch_target(app)?;
    Ok(app.clone())
}

pub fn parse_number_reply(input: &str, candidate_count: usize) -> Option<usize> {
    let input = normalize_reply(input);
    let input = input
        .strip_prefix("number ")
        .or_else(|| input.strip_prefix("option "))
        .or_else(|| input.strip_prefix("the number "))
        .or_else(|| input.strip_prefix("the "))
        .unwrap_or(&input);
    let (input, ordinal_one) = match input.strip_suffix(" one") {
        Some(ordinal) => (ordinal, true),
        None => (input, false),
    };
    if ordinal_one
        && !matches!(
            input,
            "first"
                | "second"
                | "third"
                | "fourth"
                | "fifth"
                | "sixth"
                | "seventh"
                | "eighth"
                | "ninth"
                | "tenth"
                | "eleventh"
                | "twelfth"
                | "thirteenth"
                | "fourteenth"
                | "fifteenth"
                | "sixteenth"
                | "seventeenth"
                | "eighteenth"
                | "nineteenth"
                | "twentieth"
        )
    {
        return None;
    }
    let number = match input {
        "one" | "first" => 1,
        "two" | "second" => 2,
        "three" | "third" => 3,
        "four" | "fourth" => 4,
        "five" | "fifth" => 5,
        "six" | "sixth" => 6,
        "seven" | "seventh" => 7,
        "eight" | "eighth" => 8,
        "nine" | "ninth" => 9,
        "ten" | "tenth" => 10,
        "eleven" | "eleventh" => 11,
        "twelve" | "twelfth" => 12,
        "thirteen" | "thirteenth" => 13,
        "fourteen" | "fourteenth" => 14,
        "fifteen" | "fifteenth" => 15,
        "sixteen" | "sixteenth" => 16,
        "seventeen" | "seventeenth" => 17,
        "eighteen" | "eighteenth" => 18,
        "nineteen" | "nineteenth" => 19,
        "twenty" | "twentieth" => 20,
        digits if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) => {
            digits.parse::<usize>().ok()?
        }
        _ => return None,
    };
    if number == 0 || number > candidate_count {
        None
    } else {
        Some(number - 1)
    }
}

fn normalize_reply(input: &str) -> String {
    input
        .trim()
        .trim_end_matches(['.', ',', '!', '?'])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub fn is_explicit_new_request(input: &str) -> bool {
    let text = normalize_reply(input);
    if crate::registry::find_action(&text).is_some() {
        return true;
    }
    [
        "open ",
        "launch ",
        "start ",
        "run ",
        "find ",
        "search ",
        "locate ",
        "show ",
        "go to ",
        "open folder ",
        "please open ",
        "can you open ",
        "could you open ",
        "would you open ",
        "please find ",
        "can you find ",
        "could you find ",
        "would you find ",
        "please launch ",
        "can you launch ",
        "could you launch ",
        "would you launch ",
        "please run ",
        "can you run ",
        "could you run ",
        "would you run ",
        "please search ",
        "can you search ",
        "could you search ",
        "would you search ",
        "please show ",
        "can you show ",
        "could you show ",
        "would you show ",
        "i want to show ",
        "i would like to show ",
        "i'd like to show ",
        "i want to open ",
        "i would like to open ",
        "i'd like to open ",
        "i want to launch ",
        "i would like to launch ",
        "i'd like to launch ",
        "i want to start ",
        "i would like to start ",
        "i'd like to start ",
        "i want to run ",
        "i would like to run ",
        "i'd like to run ",
        "i want to find ",
        "i would like to find ",
        "i'd like to find ",
        "i want to search ",
        "i would like to search ",
        "i'd like to search ",
    ]
    .iter()
    .any(|prefix| text.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discovery::{
        AppCatalog, DiscoveredApp, LaunchType, MatchEvidence, MatchMechanism, MatchSource,
    };
    use crate::normalization::{EntityKind, ParsedRequest, RequestAction};
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_PATH_ID: AtomicU64 = AtomicU64::new(0);

    fn test_root() -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "voiceoperator-interaction-{}-{}",
            std::process::id(),
            TEST_PATH_ID.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn file_result(path: &std::path::Path) -> FileSearchResult {
        let metadata = path.metadata().unwrap();
        FileSearchResult {
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            path: path.to_string_lossy().into_owned(),
            is_directory: metadata.is_dir(),
            size: metadata.len(),
            drive: String::new(),
            malformed: false,
            malformed_path: false,
        }
    }

    fn candidate(name: &str, id: &str, mechanism: MatchMechanism) -> MatchCandidate {
        MatchCandidate {
            app: DiscoveredApp {
                id: id.into(),
                name: name.into(),
                canonical_name: canonical_name(name),
                aliases: Vec::new(),
                launch_type: LaunchType::Executable,
                target: format!(r"C:\Apps\{id}.exe"),
                app_id: None,
                sources: vec!["test".into()],
            },
            evidence: MatchEvidence {
                query: "app".into(),
                normalized_query: "app".into(),
                matched_text: name.into(),
                mechanism,
                source: MatchSource::CanonicalName,
                rank: 4,
                fuzzy_distance: None,
            },
        }
    }

    fn pending(names: &[&str]) -> PendingInteraction {
        let candidates = names
            .iter()
            .enumerate()
            .map(|(index, name)| {
                candidate(name, &format!("app{index}"), MatchMechanism::CanonicalExact)
            })
            .collect();
        let resolution = crate::discovery::ExplainableResolution {
            kind: crate::discovery::ResolutionKind::Ambiguous,
            query: "app".into(),
            normalized_query: "app".into(),
            candidates,
        };
        PendingInteraction::Application(PendingApplicationChoice {
            request: ProcessedRequest {
                request: ParsedRequest::new(
                    RequestAction::LaunchApplication,
                    "open app",
                    vec![crate::normalization::RequestEntity::new(
                        EntityKind::ApplicationName,
                        "app",
                    )],
                )
                .unwrap(),
                outcome: ProcessingOutcome::ApplicationNeedsClarification(resolution),
            },
            source: RequestSource::Typed,
        })
    }

    #[test]
    fn selection_parser_accepts_bounded_numbers_and_ordinals_only() {
        for input in ["2", "number two", "option 2", "the second", "2."] {
            assert_eq!(parse_number_reply(input, 3), Some(1), "{input}");
        }
        for input in [
            "open version 2",
            "yes",
            "number 4",
            "0",
            "second one please",
            "number two one",
        ] {
            assert_eq!(parse_number_reply(input, 3), None, "{input}");
        }
    }

    #[test]
    fn application_choice_is_bound_to_pending_candidates() {
        let pending = pending(&["Google Chrome", "Chromium"]);
        assert!(
            matches!(pending.reply("number two"), PendingReply::SelectedApplication(c) if c.app.name == "Chromium")
        );
        assert!(
            matches!(pending.reply("google-chrome."), PendingReply::SelectedApplication(c) if c.app.name == "Google Chrome")
        );
        assert_eq!(pending.reply("yes"), PendingReply::Invalid);
        assert_eq!(pending.reply("3"), PendingReply::Invalid);
        assert_eq!(pending.reply("cancel"), PendingReply::Cancelled);
    }

    #[test]
    fn duplicate_display_names_require_numbered_selection() {
        let pending = pending(&["Notepad", "Notepad"]);
        assert_eq!(pending.reply("Notepad"), PendingReply::Invalid);
        assert!(
            matches!(pending.reply("2"), PendingReply::SelectedApplication(c) if c.app.id == "app1")
        );
    }

    #[test]
    fn file_result_selection_is_bound_to_active_order_and_unique_filename() {
        let root = test_root();
        let first = root.join("first.pdf");
        let second = root.join("second.pdf");
        std::fs::write(&first, b"one").unwrap();
        std::fs::write(&second, b"two").unwrap();
        let page = FileSearchPage::new(vec![file_result(&first), file_result(&second)], false, 20);
        let pending = PendingInteraction::FileResults(PendingFileResults {
            query: "*.pdf".into(),
            extensions: vec!["pdf".into()],
            page,
        });
        assert!(
            matches!(pending.reply("Open number two"), PendingReply::SelectedFile(file) if file.path == second.to_string_lossy())
        );
        assert!(
            matches!(pending.reply("first.pdf"), PendingReply::SelectedFile(file) if file.path == first.to_string_lossy())
        );
        assert_eq!(pending.reply("Open number 3"), PendingReply::Invalid);
        assert_eq!(pending.reply("yes"), PendingReply::Invalid);

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn duplicate_file_names_require_number_selection() {
        let root = test_root();
        let dir_a = root.join("a");
        let dir_b = root.join("b");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();
        let first = dir_a.join("report.pdf");
        let second = dir_b.join("report.pdf");
        std::fs::write(&first, b"a").unwrap();
        std::fs::write(&second, b"b").unwrap();
        let pending = PendingInteraction::FileResults(PendingFileResults {
            query: "report.pdf".into(),
            extensions: Vec::new(),
            page: FileSearchPage::new(vec![file_result(&first), file_result(&second)], false, 20),
        });
        assert_eq!(pending.reply("report.pdf"), PendingReply::Invalid);
        assert!(
            matches!(pending.reply("2"), PendingReply::SelectedFile(file) if file.path == second.to_string_lossy())
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn empty_controller_has_no_selection_and_clear_consumes_pending_state() {
        let mut controller = InteractionController::default();
        assert_eq!(controller.reply("2"), None);
        controller.replace(Some(pending(&["Google Chrome", "Chromium"])));
        assert!(controller.reply("2").is_some());
        controller.clear();
        assert_eq!(controller.reply("2"), None);
    }

    #[test]
    fn prefix_candidates_never_pass_application_revalidation() {
        let initial_candidate = candidate(
            "Google Chrome",
            "exe:c:\\apps\\chrome.exe",
            MatchMechanism::Prefix,
        );
        let catalog = AppCatalog::from_apps(vec![initial_candidate.app.clone()]);
        let mut prefix_candidate = initial_candidate;
        prefix_candidate.app.id = catalog.apps[0].id.clone();
        let error = validate_application_candidate(&prefix_candidate, &catalog).unwrap_err();
        assert!(error.contains("prefix or fuzzy"));

        let mut fuzzy = candidate("Google Chrome", "fuzzy", MatchMechanism::Fuzzy);
        fuzzy.app.id = catalog.apps[0].id.clone();
        assert!(validate_application_candidate(&fuzzy, &catalog).is_err());
    }

    #[test]
    fn new_request_detection_requires_an_action_lead_in() {
        assert!(is_explicit_new_request("Search for PDF files"));
        assert!(is_explicit_new_request("Open Notepad"));
        assert!(is_explicit_new_request("Could you show me all PDF files?"));
        assert!(is_explicit_new_request("I'd like to start Calculator"));
        assert!(!is_explicit_new_request("maybe number 2"));
        assert!(!is_explicit_new_request("yes"));
    }
}
