//! What a plugin hands the engine to build, run and debug its project: the run
//! menu's choices, the build's command, the apps F5 starts, and how to start
//! each one under its debugger.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A program and its arguments, run in a terminal.
pub type Command = (String, Vec<String>);

/// The toolbar's run menu: what F5 starts, and the choices of how.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunMenu {
    /// What F5 starts (`Api`, a startup profile's name).
    pub label: String,
    /// How it starts (`https · Debug`).
    pub detail: String,
    pub sections: Vec<RunSection>,
}

/// A titled part of the run menu ("Startup", "Configuration").
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunSection {
    pub title: String,
    /// Groups of choices, with a separator between groups.
    pub groups: Vec<Vec<RunChoice>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunChoice {
    /// What [`super::ProjectModel::select`] takes.
    pub id: String,
    pub label: String,
    pub checked: bool,
}

impl RunSection {
    pub fn choices(&self) -> impl Iterator<Item = &RunChoice> {
        self.groups.iter().flatten()
    }
}

/// What a build covers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BuildScope {
    /// The whole project.
    All,
    /// What F5 starts (the whole project when nothing is chosen).
    Startup,
    /// The part of the project an explorer row stands for.
    Row(String),
}

/// A build: its command, and the folder it runs in.
pub struct BuildPlan {
    pub command: Command,
    pub dir: PathBuf,
}

/// What F5 does: build, then start the apps.
pub struct StartPlan {
    /// What runs before the apps start; `None` when they start at once.
    pub build: Option<BuildPlan>,
    pub apps: Vec<App>,
}

/// An app F5 starts once the build succeeds.
pub struct App {
    pub name: String,
    pub dir: PathBuf,
    /// How it runs without the debugger.
    pub run: Command,
    /// The page to open once it accepts connections.
    pub browser_url: Option<String>,
    /// How it starts under the debugger.
    pub debug: DebugSetup,
}

/// Getting ready to debug an app.
pub struct DebugSetup {
    /// What its output tab says while this takes long (a download).
    pub notice: Option<String>,
    /// Finds (or installs) the debugger and says what it launches. Blocks, so
    /// the engine calls it off the UI thread.
    pub prepare: Box<dyn FnOnce() -> anyhow::Result<DebugLaunch> + Send>,
}

/// A debug adapter, and the app it launches.
pub struct DebugLaunch {
    pub adapter: DebugAdapter,
    /// The `adapterID` of the `initialize` request.
    pub adapter_id: String,
    /// The arguments of the `launch` request.
    pub launch: Value,
    /// The exception breakpoint filters to set (`user-unhandled`).
    pub exception_filters: Vec<String>,
    /// The scopes of a frame whose variables are not shown, by name (CodeLLDB's
    /// registers and the program's globals).
    pub skipped_scopes: Vec<String>,
}

/// How the engine talks to a debug adapter.
pub enum DebugAdapter {
    /// A program that speaks the protocol on its stdin and stdout.
    Stdio { program: PathBuf, args: Vec<String> },
    /// A program that listens on `port` of `127.0.0.1` (its `args` say so). Every
    /// debug session is a connection of its own: the app's, and those the adapter
    /// asks for with `startDebugging` (the processes the app starts).
    Server { program: PathBuf, args: Vec<String>, port: u16 },
}

/// An error or warning a build printed.
#[derive(Debug, Clone, PartialEq)]
pub struct Diagnostic {
    pub file: PathBuf,
    pub line: usize,
    pub column: usize,
    pub is_error: bool,
    pub code: String,
    pub message: String,
}
