mod audio;
mod commands;
mod context;
mod discovery;
mod executor;
mod file_search;
mod intent_bridge;
mod interaction;
pub mod normalization;
mod parser;
mod registry;
mod request_processing;
mod speech;

use commands::Intent;
use context::SessionContext;
use intent_bridge::IntentBridge;
use interaction::{
    InteractionController, PendingInteraction, PendingReply, RouteDisposition,
    is_explicit_new_request, validate_application_candidate,
};
use std::io::{self, Write};
use std::path::Path;

fn main() {
    let args = std::env::args().collect::<Vec<_>>();
    if let Some(index) = args.iter().position(|arg| arg == "--transcribe-file") {
        let Some(audio_path) = args.get(index + 1) else {
            eprintln!("Usage: voice_operator --transcribe-file <mono-16k-wav>");
            return;
        };
        let start = std::time::Instant::now();
        match speech::transcribe_audio(Path::new(audio_path)) {
            Ok(transcript) => println!(
                "Offline transcription ({:.2}s): {transcript}",
                start.elapsed().as_secs_f32()
            ),
            Err(error) => eprintln!("Offline transcription failed: {error}"),
        }
        return;
    }
    if std::env::args().any(|arg| arg == "--audio-info") {
        audio::list_input_devices();
        return;
    }
    if std::env::args().any(|arg| arg == "--apps") {
        print_application_catalog_diagnostic();
        return;
    }
    println!("================================");
    println!("       VoiceOperator v0.8");
    println!("================================");

    let mut context = SessionContext::default();
    let mut interaction = InteractionController::default();
    let app_catalog = discovery::AppCatalogLoader::start();
    println!("Application discovery started in the background.");
    executor::print_help();

    let mut bridge = match IntentBridge::start() {
        Ok(bridge) => {
            println!("Local Rust command router ready.");
            Some(bridge)
        }
        Err(error) => {
            println!("Local command router unavailable: {error}");
            None
        }
    };
    if bridge.is_some() {
        audio::list_input_devices();
        println!(
            "To select a microphone explicitly, set VOICEOPERATOR_INPUT_DEVICE to an exact listed name."
        );
    }

    // Voice input is push-to-talk through the console: only an explicit blank
    // ENTER at the ready prompt requests microphone activation.
    let mut listen_requested = false;
    let mut listener_state: ListenerState;
    loop {
        if listen_requested {
            listen_requested = false;
            listener_state = ListenerState::Initializing;
            println!("\nStatus: {:?}; opening microphone...", listener_state);
            let recording = audio::capture_audio_until_silence(|| {
                listener_state = ListenerState::Listening;
                println!("Status: {:?}. Speak now.", listener_state);
            });
            let recording = match recording {
                Ok(recording) => recording,
                Err(error) => {
                    listener_state = ListenerState::Error;
                    println!("Status: {:?}. Microphone error: {error}", listener_state);
                    continue;
                }
            };
            listener_state = ListenerState::Processing;
            println!(
                "Status: {:?}; processing captured speech...",
                listener_state
            );
            let asr_start = std::time::Instant::now();
            let transcription = speech::transcribe_audio(&recording);
            println!(
                "Offline transcription latency: {:.2}s",
                asr_start.elapsed().as_secs_f32()
            );
            let _ = std::fs::remove_file(&recording);
            match transcription {
                Ok(transcript) if transcript.trim().is_empty() => println!("No speech recognized."),
                Ok(transcript) => {
                    println!("\nRecognized speech: {transcript}");
                    if interaction.pending().is_some() {
                        match pending_reply(
                            &transcript,
                            &mut interaction,
                            &app_catalog,
                            &mut context,
                        ) {
                            ReplyHandling::Consumed => {}
                            ReplyHandling::NewRequest => {
                                if !route_voice(
                                    &transcript,
                                    bridge.as_mut().expect("bridge checked above"),
                                    &app_catalog,
                                    &mut interaction,
                                    &mut context,
                                ) {
                                    interaction.clear();
                                    return;
                                }
                            }
                        }
                    } else if !route_voice(
                        &transcript,
                        bridge.as_mut().expect("bridge checked above"),
                        &app_catalog,
                        &mut interaction,
                        &mut context,
                    ) {
                        interaction.clear();
                        return;
                    }
                }
                Err(error) => println!("\nTranscription error: {error}"),
            }
        }

        listener_state = ListenerState::Ready;
        println!("\nStatus: {:?} (microphone idle).", listener_state);
        println!("Press ENTER to listen for a voice command.");
        if interaction.pending().is_some() {
            println!("Or type a selection, a new command, or 'cancel'.");
        } else {
            println!("Or type a command, or type 'exit' to quit.");
        }
        print!("> ");
        if io::stdout().flush().is_err() {
            println!("Failed to flush output.");
        }
        let mut input = String::new();
        if io::stdin().read_line(&mut input).is_err() {
            println!("Failed to read input.");
            continue;
        }
        if input.trim().eq_ignore_ascii_case("exit") {
            interaction.clear();
            break;
        }
        if requests_listening(&input, bridge.is_some()) {
            listen_requested = true;
            continue;
        }
        if input.trim().is_empty() {
            println!("Voice routing is unavailable; type a command instead.");
            continue;
        }

        if interaction.pending().is_some() {
            match pending_reply(&input, &mut interaction, &app_catalog, &mut context) {
                ReplyHandling::Consumed => {
                    continue;
                }
                ReplyHandling::NewRequest => interaction.clear(),
            }
        }

        let route = parser::route_typed_command_with_catalog(&input, || app_catalog.wait());
        if let Some(route) = route {
            if !apply_route(route, &mut interaction, &mut context) {
                interaction.clear();
                break;
            }
        } else {
            if let Some(pending) = interaction.pending() {
                println!("That did not select a current candidate or result.");
                pending.present();
            } else {
                println!("I don't understand that command. Type 'help' for commands.");
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ListenerState {
    Ready,
    Initializing,
    Listening,
    Processing,
    Error,
}

fn requests_listening(input: &str, voice_available: bool) -> bool {
    input.trim().is_empty() && voice_available
}

fn print_application_catalog_diagnostic() {
    let query = std::env::args().skip_while(|arg| arg != "--apps").nth(1);
    let catalog = discovery::AppCatalogLoader::start().wait();
    println!(
        "Discovered {} application identity/identities:",
        catalog.apps.len()
    );
    for app in &catalog.apps {
        if query.as_ref().is_some_and(|q| {
            !app.name.to_lowercase().contains(&q.to_lowercase())
                && !app
                    .canonical_name
                    .to_lowercase()
                    .contains(&q.to_lowercase())
                && !app
                    .aliases
                    .iter()
                    .any(|alias| alias.to_lowercase().contains(&q.to_lowercase()))
        }) {
            continue;
        }
        println!(
            "\nName: {}\nCanonical: {}\nID: {}\nSource(s): {}\nLaunch type: {:?}\nTarget: {}\nAUMID: {}\nAliases: {}",
            app.name,
            app.canonical_name,
            app.id,
            app.sources.join(", "),
            app.launch_type,
            app.target,
            app.app_id.as_deref().unwrap_or("(none)"),
            app.aliases.join(", ")
        );
    }
    if let Some(query) = query {
        let resolution = catalog.resolve_explainable(&query);
        println!("\nResolution for {query:?}: {:?}", resolution.kind);
        for candidate in resolution.candidates {
            println!(
                "  {} — {:?} via {:?} (rank {})",
                candidate.app.name,
                candidate.evidence.mechanism,
                candidate.evidence.source,
                candidate.evidence.rank
            );
        }
    }
}

enum ReplyHandling {
    Consumed,
    NewRequest,
}

fn pending_reply(
    input: &str,
    interaction: &mut InteractionController,
    app_catalog: &discovery::AppCatalogLoader,
    context: &mut SessionContext,
) -> ReplyHandling {
    if is_more_results_reply(input) {
        let parameters = match interaction.pending() {
            Some(PendingInteraction::FileResults(pending)) => Some((
                pending.query.clone(),
                pending.extensions.clone(),
                pending.page.limit,
                pending.page.may_have_more,
            )),
            _ => None,
        };
        let Some((query, extensions, current_limit, may_have_more)) = parameters else {
            println!("There is no pending file result list to expand.");
            return ReplyHandling::Consumed;
        };
        if !may_have_more {
            println!("UFFS reported no additional indexed matches for this search.");
            return ReplyHandling::Consumed;
        }
        if current_limit >= file_search::MAX_RESULT_LIMIT {
            println!(
                "The display limit is {}. Refine the search to narrow the results.",
                file_search::MAX_RESULT_LIMIT
            );
            return ReplyHandling::Consumed;
        }
        let new_limit =
            (current_limit + file_search::DEFAULT_RESULT_LIMIT).min(file_search::MAX_RESULT_LIMIT);
        match file_search::search_files(&query, &extensions, new_limit) {
            Ok(page) if !page.results.is_empty() => {
                if let Some(pending) = PendingInteraction::file_results(query, extensions, page) {
                    pending.present();
                    interaction.replace(Some(pending));
                }
            }
            Ok(_) => println!(
                "No additional current results were available; indexed files may have changed."
            ),
            Err(error) => println!("Could not expand the result list: {error}"),
        }
        return ReplyHandling::Consumed;
    }
    let reply = interaction.reply(input).unwrap_or(PendingReply::Invalid);
    match reply {
        PendingReply::Cancelled => {
            interaction.clear();
            println!("Cancelled the pending selection.");
            ReplyHandling::Consumed
        }
        PendingReply::SelectedApplication(candidate) => {
            // Consume before validation/dispatch to prevent replay.
            interaction.clear();
            match validate_application_candidate(&candidate, &app_catalog.wait()) {
                Ok(app) => {
                    let _ = apply_route(
                        RouteDisposition::Execute(Intent::LaunchDiscoveredApp { app }),
                        interaction,
                        context,
                    );
                }
                Err(error) => println!("Application selection rejected: {error}"),
            }
            ReplyHandling::Consumed
        }
        PendingReply::SelectedFile(result) => {
            interaction.clear();
            match file_search::validate_result(&result) {
                Ok(path) => {
                    let _ = apply_route(
                        RouteDisposition::Execute(Intent::OpenPath {
                            path: path.to_string_lossy().into_owned(),
                        }),
                        interaction,
                        context,
                    );
                }
                Err(error) => println!("File selection rejected: {error}"),
            }
            ReplyHandling::Consumed
        }
        PendingReply::Invalid if is_explicit_new_request(input) => {
            interaction.clear();
            ReplyHandling::NewRequest
        }
        PendingReply::Invalid => {
            println!("Please choose one of the displayed options, or say 'cancel'.");
            if let Some(pending) = interaction.pending() {
                pending.present();
            }
            ReplyHandling::Consumed
        }
    }
}

fn is_more_results_reply(input: &str) -> bool {
    matches!(
        input
            .trim()
            .trim_end_matches(['.', '!', '?'])
            .to_ascii_lowercase()
            .as_str(),
        "more" | "show more" | "more results" | "show more results"
    )
}

fn route_voice(
    transcript: &str,
    bridge: &mut IntentBridge,
    app_catalog: &discovery::AppCatalogLoader,
    interaction: &mut InteractionController,
    context: &mut SessionContext,
) -> bool {
    match bridge.classify_route(transcript, || app_catalog.wait()) {
        Ok(route) => apply_route(route, interaction, context),
        Err(error) => {
            interaction.clear();
            println!("Intent routing error: {error}");
            true
        }
    }
}

fn apply_route(
    route: RouteDisposition,
    interaction: &mut InteractionController,
    context: &mut SessionContext,
) -> bool {
    match route {
        RouteDisposition::Execute(intent) => {
            interaction.clear();
            let (search_label, search_extensions) = match &intent {
                Intent::SearchFiles { query, extensions } => {
                    (Some(query.clone()), extensions.clone())
                }
                _ => (None, Vec::new()),
            };
            match executor::execute_intent(intent, context) {
                executor::ExecutionOutcome::Continue => true,
                executor::ExecutionOutcome::Shutdown => false,
                executor::ExecutionOutcome::FileSearch(page) => {
                    if let Some(label) = search_label {
                        if page.results.is_empty() {
                            file_search::print_results(&page, &label);
                        } else if let Some(pending) =
                            PendingInteraction::file_results(label, search_extensions, page)
                        {
                            pending.present();
                            interaction.replace(Some(pending));
                        }
                    }
                    true
                }
            }
        }
        RouteDisposition::Clarify(request, source) => {
            let pending = PendingInteraction::application(request, source);
            if let Some(pending) = pending {
                pending.present();
                interaction.replace(Some(pending));
            } else {
                println!("Application request could not be clarified.");
            }
            true
        }
        RouteDisposition::Reject(reason) => {
            interaction.clear();
            println!("Request rejected: {reason}");
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{is_more_results_reply, requests_listening};

    #[test]
    fn microphone_activation_requires_an_explicit_blank_enter() {
        assert!(requests_listening("\n", true));
        assert!(requests_listening("   \r\n", true));
        assert!(!requests_listening("open calculator", true));
        assert!(!requests_listening("exit", true));
        assert!(!requests_listening("", false));
    }

    #[test]
    fn more_results_command_is_narrow_and_does_not_capture_numbers() {
        for input in ["more", "show more", "more results", "show more results."] {
            assert!(is_more_results_reply(input));
        }
        for input in [
            "Open number 13",
            "open 3",
            "more about this",
            "show me more files",
        ] {
            assert!(!is_more_results_reply(input));
        }
    }
}
