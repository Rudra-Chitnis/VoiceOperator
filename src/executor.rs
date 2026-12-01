use crate::commands::{Application, Intent};
use crate::context::SessionContext;
use crate::discovery::{DiscoveredApp, LaunchType};
use crate::registry::ACTION_REGISTRY;

use std::path::{Path, PathBuf};
use std::process::Command;

pub fn print_help() {
    println!();
    println!("Available commands:");

    for spec in ACTION_REGISTRY {
        println!("  {:<22} {}", spec.aliases[0], spec.description);
    }

    println!("  {:<22} Open a folder by path", "go to <path>");
    println!("  {:<22} Open a folder by path", "open <path>");
    println!("  {:<22} Open a folder by path", "open folder <path>");
    println!(
        "  {:<22} Launch a discovered application",
        "launch <app name>"
    );
    println!("  {:<22} Search for files", "search for <file name>");
    println!();
}

fn launch_application(application: Application) -> Result<(), String> {
    let executable = match application {
        Application::Notepad => "notepad.exe",
        Application::Explorer => "explorer.exe",
        Application::Calculator => "calc.exe",
    };

    Command::new(executable)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Failed to launch {executable}: {e}"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LaunchStatus {
    ExecutableStarted,
    AppsFolderRequestSent,
}

fn launch_discovered_app(app: &DiscoveredApp) -> Result<LaunchStatus, String> {
    crate::discovery::validate_launch_target(app)?;
    match app.launch_type {
        LaunchType::Executable => Command::new(Path::new(&app.target))
            .spawn()
            .map(|_| LaunchStatus::ExecutableStarted)
            .map_err(|e| format!("Failed to launch {}: {e}", app.name)),
        LaunchType::Aumid => {
            let id = app.app_id.as_deref().unwrap_or(&app.target);
            let explorer = std::env::var_os("WINDIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
                .join("explorer.exe");
            if !explorer.is_file() {
                return Err("Windows Explorer executable was not found".to_string());
            }
            Command::new(explorer)
                .arg(format!("shell:AppsFolder\\{id}"))
                .spawn()
                .map(|_| LaunchStatus::AppsFolderRequestSent)
                .map_err(|e| format!("Failed to launch registered application {}: {e}", app.name))
        }
    }
}
pub fn execute_intent(intent: Intent, context: &mut SessionContext) -> bool {
    match intent {
        Intent::LaunchApplication { application } => match launch_application(application) {
            Ok(()) => {
                let name = match application {
                    Application::Notepad => "Notepad",
                    Application::Explorer => "File Explorer",
                    Application::Calculator => "Calculator",
                };

                context.remember_application(name.to_string());
                println!("Launched {name}.");
            }

            Err(error) => println!("{error}"),
        },

        Intent::LaunchDiscoveredApp { app } => match launch_discovered_app(&app) {
            Ok(LaunchStatus::ExecutableStarted) => {
                context.remember_application(app.name.clone());
                println!("Started {}.", app.name);
            }
            Ok(LaunchStatus::AppsFolderRequestSent) => {
                context.remember_application(app.name.clone());
                println!("Sent a Windows app launch request for {}.", app.name);
            }
            Err(error) => println!("{error}"),
        },

        Intent::SearchFiles { query } => {
            println!("Searching for: {query}");

            match crate::file_search::search_files(&query, 10) {
                Ok(results) => {
                    crate::file_search::print_results(&results);
                }
                Err(error) => {
                    println!("File search failed: {error}");
                }
            }
        }

        Intent::OpenPath { path } => {
            if !Path::new(&path).exists() {
                println!("Path does not exist: {path}");
                return true;
            }

            match Command::new("explorer.exe").arg(&path).spawn() {
                Ok(_) => {
                    context.remember_folder(path.clone());
                    context.remember_application("File Explorer".to_string());
                    println!("Opened: {path}");
                }

                Err(e) => println!("Failed to open path: {e}"),
            }
        }

        Intent::ReopenLastPath => match &context.last_folder {
            Some(path) => match Command::new("explorer.exe").arg(path).spawn() {
                Ok(_) => println!("Reopened: {path}"),
                Err(e) => println!("Failed to open folder: {e}"),
            },

            None => println!("No previous folder is stored in this session."),
        },

        Intent::ShowHelp => {
            print_help();
        }

        Intent::Shutdown => {
            println!("VoiceOperator shutting down.");
            return false;
        }
    }

    true
}
