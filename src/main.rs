mod audio;
mod commands;
mod context;
mod discovery;
mod executor;
mod file_search;
mod intent_bridge;
mod parser;
mod registry;
mod speech;
use context::SessionContext;
use intent_bridge::IntentBridge;
use std::io::{self, Write};

fn main() {
    println!("================================");
    println!("       VoiceOperator v0.8");
    println!("================================");

    let mut context = SessionContext::default();

    // Application discovery runs while the intent bridge and audio devices start.
    let app_catalog = discovery::AppCatalogLoader::start();
    println!("Application discovery started in the background.");

    executor::print_help();

    // Start the semantic intent bridge.
    let mut bridge = match IntentBridge::start() {
        Ok(bridge) => {
            println!("Semantic router connected.");
            Some(bridge)
        }
        Err(error) => {
            println!("Semantic router unavailable: {error}");
            None
        }
    };

    // Repeated voice command session.
    if bridge.is_some() {
        audio::list_input_devices();
    }

    loop {
        if bridge.is_some() {
            println!("\n================================");
            println!("Voice command session");
            println!("================================");

            audio::capture_audio_until_silence();

            match speech::transcribe_audio("data/whisper_input.wav") {
                Ok(transcript) => {
                    if transcript.trim().is_empty() {
                        println!("No speech recognized.");
                    } else {
                        println!("\nRecognized speech: {transcript}");

                        if let Some(bridge) = bridge.as_mut() {
                            let catalog = app_catalog.wait();
                            match bridge.classify(&transcript, &catalog) {
                                Ok(Some(intent)) => {
                                    println!("Executing approved intent...");

                                    if !executor::execute_intent(intent, &mut context) {
                                        return;
                                    }
                                }

                                Ok(None) => {
                                    println!("Command rejected, unresolved, or ambiguous.");
                                }

                                Err(error) => {
                                    println!("Intent routing error: {error}");
                                }
                            }
                        }
                    }
                }

                Err(error) => {
                    println!("\nTranscription error: {error}");
                }
            }
        }

        // After a voice session, allow another voice command
        // or a typed command.
        println!("\nPress ENTER to record another voice command.");
        println!("Or type a command, or type 'exit' to quit.");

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
            break;
        }

        // Empty input starts another voice session when available.
        if input.trim().is_empty() && bridge.is_some() {
            continue;
        }

        // Otherwise, treat the input as a typed command.
        let input_lower = input.trim().to_lowercase();
        let catalog = if input_lower.starts_with("open ")
            || input_lower.starts_with("launch ")
            || input_lower.starts_with("start ")
        {
            app_catalog.wait()
        } else {
            app_catalog.try_snapshot().unwrap_or_default()
        };
        match parser::parse_command(&input, &catalog) {
            Some(intent) => {
                if !executor::execute_intent(intent, &mut context) {
                    break;
                }
            }

            None => {
                println!(
                    "I don't understand that command, or the app match is ambiguous. Type 'help' for commands."
                );
            }
        }
    }
}
