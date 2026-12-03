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
#[derive(Debug)]
pub enum ExecutionOutcome {
    Continue,
    Shutdown,
    FileSearch(crate::file_search::FileSearchPage),
}

pub fn execute_intent(intent: Intent, context: &mut SessionContext) -> ExecutionOutcome {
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

        Intent::SearchFiles { query, extensions } => {
            println!("Searching for: {query}");

            match crate::file_search::search_files(
                &query,
                &extensions,
                crate::file_search::DEFAULT_RESULT_LIMIT,
            ) {
                Ok(page) => {
                    return ExecutionOutcome::FileSearch(page);
                }
                Err(error) => {
                    println!("File search failed: {error}");
                }
            }
        }

        Intent::OpenPath { path } => {
            match open_path_with(Path::new(&path), |existing_path| {
                Command::new("explorer.exe")
                    .arg(existing_path)
                    .spawn()
                    .map(|_| ())
                    .map_err(|error| format!("Failed to open path: {error}"))
            }) {
                Ok(()) => {
                    let remembered = if Path::new(&path).is_dir() {
                        path.clone()
                    } else {
                        Path::new(&path)
                            .parent()
                            .map(|parent| parent.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.clone())
                    };
                    context.remember_folder(remembered);
                    context.remember_application("File Explorer".to_string());
                    println!("Opened: {path}");
                }

                Err(error) => println!("{error}"),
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
            return ExecutionOutcome::Shutdown;
        }
    }

    ExecutionOutcome::Continue
}

/// Shared validation boundary for explicit paths and selected search results.
/// The injected dispatcher makes this safety check testable without launching
/// Explorer in unit tests.
pub fn open_path_with(
    path: &Path,
    dispatch: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("Path does not exist: {}", path.display()));
    }
    dispatch(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_dispatch_receives_only_the_validated_existing_path() {
        let path = std::env::temp_dir().join(format!(
            "voiceoperator-open-test-{}.txt",
            std::process::id()
        ));
        std::fs::write(&path, b"fixture").unwrap();
        let mut dispatched = false;
        open_path_with(&path, |received| {
            dispatched = true;
            assert_eq!(received, path.as_path());
            Ok(())
        })
        .unwrap();
        assert!(dispatched);
        let _ = std::fs::remove_file(&path);

        let missing = path.with_file_name("voiceoperator-missing-open-test.txt");
        assert!(open_path_with(&missing, |_| panic!("missing path must not dispatch")).is_err());
    }
}
