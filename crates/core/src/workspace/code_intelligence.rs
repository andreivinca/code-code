//! Code intelligence: the language server the project's plugin names, which
//! starts with the first document it reads, the documents it is kept told
//! about, and Go to Definition for the editors and for agents.

use std::future::Future;
use std::path::Path;
use std::rc::Rc;

use lsp_types::{LocationLink, Position};

use super::Workspace;
use crate::language_server::{LanguageServer, LanguageServerSpec, Notification, char_column, path_from_uri, utf16_column};
use crate::runtime;

/// Where the workspace's language server is.
#[derive(Default)]
pub(super) enum ServerState {
    /// Not needed yet: no document it reads has been opened.
    #[default]
    Off,
    /// Being installed, started or handed the project.
    Starting,
    Running {
        server: Rc<LanguageServer>,
        /// Whether the project has loaded; until then answers may miss symbols.
        loaded: bool,
    },
    /// It could not be installed or started; the message says why.
    Failed(String),
}

impl ServerState {
    fn server(&self) -> Option<Rc<LanguageServer>> {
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

impl Workspace {
    /// The language server the project's plugin names, if it has one.
    fn server_spec(&self) -> Option<LanguageServerSpec> {
        self.project.as_ref()?.model().language_server()
    }

    /// Whether the project's language server reads `path`: Go to Definition works there.
    pub fn has_code_intelligence(&self, path: &Path) -> bool {
        self.server_spec().is_some_and(|spec| reads(&spec, path))
    }

    /// A document showing `path` opened: start the language server the first time,
    /// or tell the running one about it, when the server reads it.
    pub(super) fn server_doc_opened(&mut self, path: &Path) {
        if !self.has_code_intelligence(path) {
            return;
        }
        match self.code_intelligence.server() {
            Some(server) => {
                if let Some(text) = self.open_text(path) {
                    server.set_text(path, text);
                }
            }
            None => self.start_language_server(),
        }
    }

    /// The server's copy of a document follows its text.
    pub(super) fn server_text_changed(&self, path: &Path) {
        let Some(server) = self.code_intelligence.server() else {
            return;
        };
        if !self.has_code_intelligence(path) {
            return;
        }
        if let Some(text) = self.open_text(path) {
            server.set_text(path, text);
        }
    }

    /// A document's file moved from `from` to `to`: the server forgets the old
    /// path, and hears of the new one if it still reads it.
    pub(super) fn server_doc_moved(&mut self, from: &Path, to: &Path) {
        self.server_doc_closed(from);
        self.server_doc_opened(to);
    }

    /// The document at `path` closed; the server reads that file from the disk again.
    pub(super) fn server_doc_closed(&self, path: &Path) {
        if let Some(server) = self.code_intelligence.server() {
            server.close(path);
        }
    }

    /// The text of the open file document at `path`.
    fn open_text(&self, path: &Path) -> Option<&str> {
        self.file_document(path).and_then(|ix| self.docs[ix].text())
    }

    /// Install (the first time) and start the language server on the project, in the background.
    fn start_language_server(&mut self) {
        if !matches!(self.code_intelligence, ServerState::Off) {
            return;
        }
        let Some(spec) = self.server_spec() else {
            return;
        };
        self.code_intelligence = ServerState::Starting;
        if (spec.find)().is_none() {
            self.set_status(format!("Installing the {} language server, only this once...", spec.name));
        }
        let install = runtime::background(spec.install);
        let this = self.this.clone();
        runtime::spawn(async move {
            let started = install.await.and_then(|program| LanguageServer::start(&program, &spec));
            let (server, notifications) = match started {
                Ok(started) => started,
                Err(error) => {
                    let _ = this.update(|this| this.language_server_failed(spec.name, error));
                    return;
                }
            };
            let server = Rc::new(server);
            let listener = this.clone();
            let loaded = spec.loaded;
            runtime::spawn(async move {
                while let Ok(notification) = notifications.recv().await {
                    if listener.update(|this| this.on_server_notification(loaded, notification)).is_err() {
                        return;
                    }
                }
            })
            .detach();
            let initialized = server.initialize(&spec.root, spec.open).await;
            let _ = this.update(|this| match initialized {
                Ok(()) => this.language_server_ready(server, spec.name, loaded.is_none()),
                Err(error) => this.language_server_failed(spec.name, error),
            });
        })
        .detach();
    }

    /// Hand the running server the documents it reads that are open now.
    fn language_server_ready(&mut self, server: Rc<LanguageServer>, name: &str, loaded: bool) {
        if !matches!(self.code_intelligence, ServerState::Starting) {
            return;
        }
        for doc in self.docs.iter().filter(|d| self.has_code_intelligence(&d.path)) {
            if let Some(text) = doc.text() {
                server.set_text(&doc.path, text);
            }
        }
        self.code_intelligence = ServerState::Running { server, loaded };
        if !loaded {
            self.set_status(format!("Loading the {name} projects..."));
        }
    }

    fn language_server_failed(&mut self, name: &str, error: anyhow::Error) {
        let message = format!("{name} code intelligence is off: {error:#}");
        self.code_intelligence = ServerState::Failed(message.clone());
        self.report_error(message);
    }

    fn on_server_notification(&mut self, loaded: Option<&'static str>, notification: Notification) {
        if Some(notification.method.as_str()) != loaded {
            return;
        }
        if let ServerState::Running { loaded, .. } = &mut self.code_intelligence {
            *loaded = true;
        }
        self.set_status("Ready");
    }

    /// End the language server; it starts again with the next document it reads.
    pub(super) fn stop_language_server(&mut self) {
        self.code_intelligence = ServerState::Off;
    }

    /// Where the symbol at a protocol `position` (UTF-16 columns) of the document
    /// `path` is defined, as an editor asks; `None` while the server is not running.
    pub fn definition_request(&self, path: &Path, position: Position) -> Option<impl Future<Output = anyhow::Result<Vec<LocationLink>>> + use<>> {
        if !self.has_code_intelligence(path) {
            return None;
        }
        Some(self.code_intelligence.server()?.definitions(path, position))
    }

    /// For agents: start the language server, unless it runs already, to look up
    /// symbols of `path`.
    pub fn start_language_server_for(&mut self, path: &Path) -> anyhow::Result<()> {
        anyhow::ensure!(path.is_file(), "No such file: {}", path.display());
        let spec = self.code_intelligence_spec()?;
        anyhow::ensure!(reads(&spec, path), "Code intelligence works in {} files; {} is not one", spec.name, path.display());
        self.start_project_language_server()
    }

    /// For agents: start the language server, unless it runs already, to look up
    /// symbols anywhere in the project.
    pub fn start_project_language_server(&mut self) -> anyhow::Result<()> {
        self.code_intelligence_spec()?;
        if matches!(self.code_intelligence, ServerState::Failed(_)) {
            self.code_intelligence = ServerState::Off;
        }
        self.start_language_server();
        Ok(())
    }

    /// The project's language server, or why there is none.
    fn code_intelligence_spec(&self) -> anyhow::Result<LanguageServerSpec> {
        self.server_spec().ok_or_else(|| anyhow::anyhow!("Code intelligence needs a project with a language server (a .NET solution, a Node.js package, a Go module, a Cargo package); this one has none"))
    }

    /// Whether there is nothing to wait for before asking the language server:
    /// it has loaded the project, or it failed.
    pub fn language_server_settled(&self) -> bool {
        matches!(self.code_intelligence, ServerState::Running { loaded: true, .. } | ServerState::Failed(_))
    }

    /// For agents: where the symbol at `line` and `column` (one-based, the column
    /// in characters) of `path` is defined. Answers what the server knows now.
    pub fn definitions_at(&self, path: &Path, line: usize, column: usize) -> anyhow::Result<impl Future<Output = anyhow::Result<Vec<LocationLink>>> + use<>> {
        let position = self.protocol_position(path, line, column)?;
        Ok(self.running_server()?.definitions(path, position))
    }

    /// The running language server, for agents; an error says why it does not run.
    pub(super) fn running_server(&self) -> anyhow::Result<Rc<LanguageServer>> {
        match &self.code_intelligence {
            ServerState::Running { server, .. } => Ok(server.clone()),
            ServerState::Failed(message) => anyhow::bail!("{message}"),
            ServerState::Off | ServerState::Starting => anyhow::bail!("The language server is still starting; try again in a moment"),
        }
    }

    /// The protocol position (zero-based, the column in UTF-16 units) of `line` and
    /// `column` (one-based, the column in characters) of `path`.
    pub(super) fn protocol_position(&self, path: &Path, line: usize, column: usize) -> anyhow::Result<Position> {
        anyhow::ensure!(line > 0 && column > 0, "Lines and columns start at 1");
        let row = line - 1;
        let text = self.line_text(path, row).ok_or_else(|| anyhow::anyhow!("{} has no line {line}", path.display()))?;
        let byte_column = text.char_indices().nth(column - 1).map_or(text.len(), |(i, _)| i);
        Ok(Position::new(row as u32, utf16_column(&text, byte_column)))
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
        let (text, _) = self.file_text(path).ok()?;
        text.split('\n').nth(row).map(str::to_string)
    }
}

/// Whether the server of `spec` reads `path`.
fn reads(spec: &LanguageServerSpec, path: &Path) -> bool {
    (spec.language_id)(path).is_some()
}
