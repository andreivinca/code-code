//! C# code intelligence: the workspace's Roslyn language server, which starts
//! with the first C# document, the documents it is kept told about, and Go to
//! Definition for the editors and for agents.

use std::future::Future;
use std::path::Path;
use std::rc::Rc;

use lsp_types::{LocationLink, Position};

use super::Workspace;
use crate::document;
use crate::language_server::{self, Notification, PROJECTS_LOADED, RoslynServer, char_column, path_from_uri, utf16_column};
use crate::runtime;

/// Where the workspace's language server is.
#[derive(Default)]
pub(super) enum ServerState {
    /// Not needed yet: no C# document has been opened.
    #[default]
    Off,
    /// Being installed, started or handed the solution.
    Starting,
    Running {
        server: Rc<RoslynServer>,
        /// Whether the solution's projects have loaded; until then answers may miss symbols.
        loaded: bool,
    },
    /// It could not be installed or started; the message says why.
    Failed(String),
}

impl ServerState {
    fn server(&self) -> Option<Rc<RoslynServer>> {
        match self {
            ServerState::Running { server, .. } => Some(server.clone()),
            _ => None,
        }
    }
}

/// A definition as callers read it: file, one-based line and column (in characters),
/// and the text of that line.
pub struct Definition {
    pub path: std::path::PathBuf,
    pub line: u32,
    pub column: u32,
    pub text: String,
}

/// Whether `path` is a document the C# language server reads.
pub fn is_csharp(path: &Path) -> bool {
    document::language_for(path) == "csharp"
}

impl Workspace {
    /// A C# document showing `path` opened: start the language server the first
    /// time, or tell the running one about it. Only a .NET solution has one.
    pub(super) fn csharp_doc_opened(&mut self, path: &Path) {
        if self.solution().is_none() {
            return;
        }
        match self.csharp.server() {
            Some(server) => {
                if let Some(text) = self.open_text(path) {
                    server.set_text(path, text);
                }
            }
            None => self.start_csharp_server(),
        }
    }

    /// The server's copy of a C# document follows its text.
    pub(super) fn csharp_text_changed(&self, path: &Path) {
        let Some(server) = self.csharp.server() else { return };
        if !is_csharp(path) {
            return;
        }
        if let Some(text) = self.open_text(path) {
            server.set_text(path, text);
        }
    }

    /// A document's file moved from `from` to `to`: the server forgets the old
    /// path, and hears of the new one if it is still a C# document.
    pub(super) fn csharp_doc_moved(&mut self, from: &Path, to: &Path) {
        self.csharp_doc_closed(from);
        if is_csharp(to) {
            self.csharp_doc_opened(to);
        }
    }

    /// The document at `path` closed; the server reads that file from the disk again.
    pub(super) fn csharp_doc_closed(&self, path: &Path) {
        if let Some(server) = self.csharp.server() {
            server.close(path);
        }
    }

    /// The text of the open file document at `path`.
    fn open_text(&self, path: &Path) -> Option<&str> {
        self.docs.iter().find(|d| !d.is_diff() && crate::paths::same_path(&d.path, path)).and_then(|d| d.text())
    }

    /// Install (the first time) and start the language server on the solution, in the background.
    fn start_csharp_server(&mut self) {
        if !matches!(self.csharp, ServerState::Off) {
            return;
        }
        let Some(solution) = self.solution().cloned() else { return };
        self.csharp = ServerState::Starting;
        if language_server::find_roslyn().is_none() {
            self.set_status("Installing the C# language server, only this once...");
        }
        let install = runtime::background(language_server::ensure_roslyn);
        let this = self.this.clone();
        runtime::spawn(async move {
            let started = install.await.and_then(|program| RoslynServer::start(&program));
            let (server, notifications) = match started {
                Ok(started) => started,
                Err(error) => {
                    let _ = this.update(|this| this.csharp_server_failed(error));
                    return;
                }
            };
            let server = Rc::new(server);
            let listener = this.clone();
            runtime::spawn(async move {
                while let Ok(notification) = notifications.recv().await {
                    if listener.update(|this| this.on_csharp_notification(notification)).is_err() {
                        return;
                    }
                }
            })
            .detach();
            let initialized = server.initialize(&solution.path).await;
            let _ = this.update(|this| match initialized {
                Ok(()) => this.csharp_server_ready(server),
                Err(error) => this.csharp_server_failed(error),
            });
        })
        .detach();
    }

    /// Hand the running server the C# documents open now.
    fn csharp_server_ready(&mut self, server: Rc<RoslynServer>) {
        if !matches!(self.csharp, ServerState::Starting) {
            return;
        }
        for doc in self.docs.iter().filter(|d| is_csharp(&d.path)) {
            if let Some(text) = doc.text() {
                server.set_text(&doc.path, text);
            }
        }
        self.csharp = ServerState::Running { server, loaded: false };
        self.set_status("Loading the C# projects...");
    }

    fn csharp_server_failed(&mut self, error: anyhow::Error) {
        let message = format!("C# code intelligence is off: {error:#}");
        self.csharp = ServerState::Failed(message.clone());
        self.set_status(message);
    }

    fn on_csharp_notification(&mut self, notification: Notification) {
        if notification.method != PROJECTS_LOADED {
            return;
        }
        if let ServerState::Running { loaded, .. } = &mut self.csharp {
            *loaded = true;
        }
        self.set_status("Ready");
    }

    /// End the language server; it starts again with the next C# document.
    pub(super) fn stop_csharp_server(&mut self) {
        self.csharp = ServerState::Off;
    }

    /// Where the symbol at a protocol `position` (UTF-16 columns) of the C# document
    /// `path` is defined, as an editor asks; `None` while the server is not running.
    pub fn definition_request(&self, path: &Path, position: Position) -> Option<impl Future<Output = anyhow::Result<Vec<LocationLink>>> + use<>> {
        if self.solution().is_none() || !is_csharp(path) {
            return None;
        }
        Some(self.csharp.server()?.definitions(path, position))
    }

    /// For agents: start the language server, unless it runs already, to look up
    /// symbols of `path`.
    pub fn start_csharp_for(&mut self, path: &Path) -> anyhow::Result<()> {
        anyhow::ensure!(path.is_file(), "No such file: {}", path.display());
        anyhow::ensure!(is_csharp(path), "Go to definition works in C# files; {} is not one", path.display());
        anyhow::ensure!(self.solution().is_some(), "Go to definition needs a .NET solution; this project is a folder");
        if matches!(self.csharp, ServerState::Failed(_)) {
            self.csharp = ServerState::Off;
        }
        self.start_csharp_server();
        Ok(())
    }

    /// Whether there is nothing to wait for before asking the language server:
    /// it has loaded the solution, or it failed.
    pub fn csharp_settled(&self) -> bool {
        matches!(self.csharp, ServerState::Running { loaded: true, .. } | ServerState::Failed(_))
    }

    /// For agents: where the symbol at `line` and `column` (one-based, the column
    /// in characters) of `path` is defined. Answers what the server knows now.
    pub fn definitions_at(&self, path: &Path, line: usize, column: usize) -> anyhow::Result<impl Future<Output = anyhow::Result<Vec<LocationLink>>> + use<>> {
        anyhow::ensure!(line > 0 && column > 0, "Lines and columns start at 1");
        let server = match &self.csharp {
            ServerState::Running { server, .. } => server.clone(),
            ServerState::Failed(message) => anyhow::bail!("{message}"),
            ServerState::Off | ServerState::Starting => anyhow::bail!("The C# language server is still starting; try again in a moment"),
        };
        let row = line - 1;
        let text = self.line_text(path, row).ok_or_else(|| anyhow::anyhow!("{} has no line {line}", path.display()))?;
        let byte_column = text.char_indices().nth(column - 1).map_or(text.len(), |(i, _)| i);
        Ok(server.definitions(path, Position::new(row as u32, utf16_column(&text, byte_column))))
    }

    /// Definitions as agents read them: file, one-based line and column (in
    /// characters), and the text of that line.
    pub fn describe_definitions(&self, links: &[LocationLink]) -> Vec<Definition> {
        links
            .iter()
            .filter_map(|link| {
                let path = path_from_uri(&link.target_uri)?;
                let start = link.target_selection_range.start;
                let text = self.line_text(&path, start.line as usize).unwrap_or_default();
                Some(Definition { column: char_column(&text, start.character) + 1, line: start.line + 1, text: text.trim().to_string(), path })
            })
            .collect()
    }

    /// Line `row` (zero-based) of `path`: as its document holds it when it is open, else from the disk.
    fn line_text(&self, path: &Path, row: usize) -> Option<String> {
        let text = match self.open_text(path) {
            Some(text) => text.to_string(),
            None => document::load(path).ok()?.0,
        };
        text.split('\n').nth(row).map(str::to_string)
    }
}
