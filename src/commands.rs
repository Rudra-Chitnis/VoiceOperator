use crate::discovery::DiscoveredApp;

#[derive(Debug)]
pub enum Intent {
    LaunchApplication {
        application: Application,
    },

    LaunchDiscoveredApp {
        app: DiscoveredApp,
    },

    SearchFiles {
        query: String,
        extensions: Vec<String>,
    },

    OpenPath {
        path: String,
    },

    ReopenLastPath,

    ShowHelp,

    Shutdown,
}

#[derive(Debug, Clone, Copy)]
pub enum Application {
    Notepad,
    Explorer,
    Calculator,
}
