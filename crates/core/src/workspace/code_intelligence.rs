//! Code intelligence: the language server the project's plugin names, which
//! starts with the first document it reads, the documents it is kept told
//! about, and Go to Definition for the editors and for agents.

pub(super) mod live_diagnostics;
pub(super) mod refactoring;
pub(super) mod symbol_edits;
pub(super) mod symbols;

use std::collections::HashSet;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

use lsp_types::{DocumentSymbol, DocumentSymbolResponse, Location, LocationLink, Position, SymbolKind, Uri};
use serde::{Deserialize, Serialize};

use super::command::done;
use super::{Pending, Reply, Workspace};
use crate::language_server::{
    Diagnostics, LanguageServer, LanguageServerSpec, Notification, PUBLISH_DIAGNOSTICS, Work, WorkInProgress, char_column, path_from_uri, utf16_column,
};
use crate::paths::same_path;
use crate::runtime;
use live_diagnostics::open_spelling;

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
        /// The work it reports doing now, such as indexing.
        work: WorkInProgress,
        /// When it last reported on its work.
        worked: Option<Instant>,
        /// The problems it finds in the code, as it last told them.
        diagnostics: Diagnostics,
    },
    /// It could not be installed or started; the message says why.
    Failed(String),
}

impl ServerState {
    pub(super) fn server(&self) -> Option<Rc<LanguageServer>> {
        match self {
            ServerState::Running { server, .. } => Some(server.clone()),
            _ => None,
        }
    }
}

/// What the project's language server is doing before its answers are complete, as
/// the status bar says it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ServerWork {
    /// The language the server is for, as its plugin names it (`C#`).
    pub language: String,
    pub work: Work,
}

/// How many files that changed on the disk together the server is handed at most:
/// more is a checkout or a generator at work, not an edit.
const FOLLOWED_AT_ONCE: usize = 50;

/// The method of the notification a server reports its work with.
const PROGRESS: &str = "$/progress";

/// A definition as callers read it: file, one-based line and column (in characters),
/// and the text of that line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Definition {
    pub path: std::path::PathBuf,
    pub line: u32,
    pub column: u32,
    pub text: String,
}

/// A place a symbol is used, as callers read it: file, one-based line and column
/// (in characters), and the text of that line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reference {
    pub path: std::path::PathBuf,
    pub line: u32,
    pub column: u32,
    pub text: String,
}

/// A symbol of a document with how many places use it, as an editor shows above
/// its declaration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SymbolReferences {
    pub name: String,
    /// Where its name starts, a protocol position (UTF-16 column).
    pub position: Position,
    /// The places that use it, its declaration aside.
    pub count: usize,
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
    pub(super) fn server_text_changed(&mut self, path: &Path) {
        let Some(server) = self.code_intelligence.server() else {
            return;
        };
        if !self.has_code_intelligence(path) {
            return;
        }
        if let Some(text) = self.open_text(path) {
            server.set_text(path, text);
            self.references_revision += 1;
            self.ask_diagnostics_soon();
        }
    }

    /// A document's file moved from `from` to `to`: the server forgets the old
    /// path, and hears of the new one if it still reads it.
    pub(super) fn server_doc_moved(&mut self, from: &Path, to: &Path) {
        self.server_doc_closed(from);
        self.server_doc_opened(to);
    }

    /// The document at `path` closed; the server reads that file from the disk again.
    pub(super) fn server_doc_closed(&mut self, path: &Path) {
        if let Some(server) = self.code_intelligence.server() {
            server.close(path);
            self.server_stopped_following(path);
        }
    }

    /// Files changed on the disk: the server hears of it, as it may watch no files
    /// itself. The changed files it reads are handed to it, so that it follows what
    /// other tools (an agent's own) edit and says what is wrong there; the files it
    /// was handed before follow the disk too. A server that reports problems by
    /// itself is then made to look at its other open files again: not every server
    /// does after a file they use changed.
    pub(super) fn server_disk_changed(&mut self, modified: &HashSet<PathBuf>, restructured: &HashSet<PathBuf>) {
        let Some(server) = self.code_intelligence.server() else {
            return;
        };
        if !server.disk_changed(modified, restructured) {
            return;
        }
        let changed: Vec<&PathBuf> = modified.iter().chain(restructured).filter(|path| path.is_file() && self.has_code_intelligence(path)).collect();
        if changed.len() <= FOLLOWED_AT_ONCE {
            for path in &changed {
                let path = open_spelling(&server, path).unwrap_or_else(|| path.to_path_buf());
                if let Ok((text, _)) = self.file_text(&path) && server.set_text(&path, &text) {
                    server.saved(&path);
                }
            }
        }
        self.server_files_follow_disk();
        if server.answers_diagnostics() {
            self.ask_diagnostics_soon();
            return;
        }
        for path in server.open_paths().into_iter().filter(|path| !changed.iter().any(|changed| same_path(changed, path))) {
            if let Ok((text, _)) = self.file_text(&path) {
                server.look_again(&path, &text);
            }
        }
    }

    /// An agent wrote `text` to the file `path`, which no document shows: a running
    /// server that reads it is handed it, and follows the file from then on.
    pub(super) fn server_file_written(&mut self, path: &Path, text: &str) {
        let Some(server) = self.code_intelligence.server() else {
            return;
        };
        if self.has_code_intelligence(path) {
            let path = open_spelling(&server, path).unwrap_or_else(|| path.to_path_buf());
            server.set_text(&path, text);
            server.saved(&path);
            self.ask_diagnostics_soon();
        }
    }

    /// The document at `path` holds what the disk holds now: saved, or read again.
    pub(super) fn server_doc_saved(&self, path: &Path) {
        if let Some(server) = self.code_intelligence.server() {
            server.saved(path);
        }
    }

    /// The text of the open file document at `path`.
    fn open_text(&self, path: &Path) -> Option<&str> {
        self.file_buffer(path).and_then(|ix| self.docs[ix].text())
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
        self.code_intelligence = ServerState::Running { server, loaded, work: WorkInProgress::default(), worked: None, diagnostics: Diagnostics::default() };
        self.references_revision += 1;
        self.ask_diagnostics_soon();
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
        if notification.method == PROGRESS {
            self.on_server_progress(&notification.params);
            return;
        }
        if notification.method == PUBLISH_DIAGNOSTICS {
            self.on_diagnostics_published(&notification.params);
            return;
        }
        if Some(notification.method.as_str()) != loaded {
            return;
        }
        if let ServerState::Running { loaded, .. } = &mut self.code_intelligence {
            *loaded = true;
        }
        self.references_revision += 1;
        self.ask_diagnostics_soon();
        self.set_status("Ready");
    }

    /// The server began, moved on with or ended a piece of work. What it finds may
    /// change once all of it has ended, so the references are counted again then.
    fn on_server_progress(&mut self, params: &serde_json::Value) {
        let ServerState::Running { work, worked, .. } = &mut self.code_intelligence else {
            return;
        };
        *worked = Some(Instant::now());
        let before = work.first().cloned();
        work.report(params);
        let (now, ended) = (work.first().cloned(), work.is_empty());
        if now == before {
            return;
        }
        if ended {
            self.references_revision += 1;
            self.ask_diagnostics_soon();
        }
        self.changed();
    }

    /// What the language server is doing before its answers are complete: starting,
    /// loading the project, or the work it reports (indexing); `None` once it has
    /// settled, and for a project without one running.
    pub fn server_work(&self) -> Option<ServerWork> {
        let named = |title: &str| Work { title: title.to_string(), message: None, percentage: None };
        let work = match &self.code_intelligence {
            ServerState::Off | ServerState::Failed(_) => return None,
            ServerState::Starting => named("Starting"),
            ServerState::Running { work, loaded, .. } => match (work.first(), loaded) {
                (Some(work), _) => work.clone(),
                (None, false) => named("Loading projects"),
                (None, true) => return None,
            },
        };
        Some(ServerWork { language: self.server_spec()?.name.to_string(), work })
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

    /// What implements the symbol at a protocol `position` of the document `path`, as
    /// an editor asks; `None` while the server is not running.
    pub fn implementation_request(&self, path: &Path, position: Position) -> Option<impl Future<Output = anyhow::Result<Vec<LocationLink>>> + use<>> {
        if !self.has_code_intelligence(path) {
            return None;
        }
        Some(self.code_intelligence.server()?.implementations(path, position))
    }

    /// Where the symbol at a protocol `position` of the document `path` is used, its
    /// declaration aside, as an editor asks; `None` while the server is not running.
    pub fn references_request(&self, path: &Path, position: Position) -> Option<impl Future<Output = anyhow::Result<Vec<Location>>> + use<>> {
        if !self.has_code_intelligence(path) {
            return None;
        }
        Some(self.code_intelligence.server()?.references(path, position, false))
    }

    /// The symbols of the document `path` that editors count references of (types and
    /// their members, not fields or locals), with their counts, as an editor asks;
    /// `None` until the server has loaded the project, as counts before that miss places.
    pub fn reference_counts_request(&self, path: &Path) -> Option<impl Future<Output = anyhow::Result<Vec<SymbolReferences>>> + use<>> {
        if !self.has_code_intelligence(path) {
            return None;
        }
        let ServerState::Running { server, loaded: true, .. } = &self.code_intelligence else {
            return None;
        };
        let (server, path) = (server.clone(), path.to_path_buf());
        Some(async move {
            let symbols: Vec<DeclaredSymbol> = declared(server.document_symbols(&path).await?).into_iter().filter(|s| counts_references(s.kind)).collect();
            // Every request goes out before the first answer is awaited, so the server works on them together.
            let requests: Vec<_> = symbols.iter().map(|s| server.references(&path, s.position, false)).collect();
            let mut counted = Vec::with_capacity(symbols.len());
            for (symbol, request) in symbols.into_iter().zip(requests) {
                counted.push(SymbolReferences { count: request.await?.len(), name: symbol.name, position: symbol.position });
            }
            Ok(counted)
        })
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

    /// For agents: what implements the symbol at `line` and `column` (one-based, the
    /// column in characters) of `path`. Answers what the server knows now.
    pub fn implementations_at(&self, path: &Path, line: usize, column: usize) -> anyhow::Result<impl Future<Output = anyhow::Result<Vec<LocationLink>>> + use<>> {
        let position = self.protocol_position(path, line, column)?;
        Ok(self.running_server()?.implementations(path, position))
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

    /// For agents: where the symbol at `line` and `column` (one-based, the column in
    /// characters) of `path` is used, its declaration aside. Answers what the server knows now.
    pub fn references_at(&self, path: &Path, line: usize, column: usize) -> anyhow::Result<impl Future<Output = anyhow::Result<Vec<Location>>> + use<>> {
        let position = self.protocol_position(path, line, column)?;
        Ok(self.running_server()?.references(path, position, false))
    }

    /// What implements the symbol at a protocol `position` of `path`, with the text of each line.
    pub(super) fn implementations(&self, path: &Path, position: Position) -> Pending {
        let Some(request) = self.implementation_request(path, position) else {
            return done(Ok(Reply::Implementations(Vec::new())));
        };
        let this = self.this.clone();
        Box::pin(async move {
            let links = request.await?;
            this.read_with(|workspace| Reply::Implementations(workspace.describe_definitions(&links)))
        })
    }

    /// Where the symbol at a protocol `position` of `path` is used, with the text of each line.
    pub(super) fn references(&self, path: &Path, position: Position) -> Pending {
        let Some(request) = self.references_request(path, position) else {
            return done(Ok(Reply::References(Vec::new())));
        };
        let this = self.this.clone();
        Box::pin(async move {
            let locations = request.await?;
            this.read_with(|workspace| Reply::References(workspace.describe_references(&locations)))
        })
    }

    /// Definitions as agents read them: file, one-based line and column (in
    /// characters), and the text of that line.
    pub fn describe_definitions(&self, links: &[LocationLink]) -> Vec<Definition> {
        links
            .iter()
            .filter_map(|link| {
                let (path, line, column, text) = self.describe_place(&link.target_uri, link.target_selection_range.start)?;
                Some(Definition { path, line, column, text })
            })
            .collect()
    }

    /// References as agents read them: file, one-based line and column (in
    /// characters), and the text of that line.
    pub fn describe_references(&self, locations: &[Location]) -> Vec<Reference> {
        locations
            .iter()
            .filter_map(|location| {
                let (path, line, column, text) = self.describe_place(&location.uri, location.range.start)?;
                Some(Reference { path, line, column, text })
            })
            .collect()
    }

    /// The file of `uri`, the one-based line and column (in characters) of the protocol
    /// position `start`, and the text of that line; `None` for a URI that names no file.
    fn describe_place(&self, uri: &Uri, start: Position) -> Option<(std::path::PathBuf, u32, u32, String)> {
        let path = path_from_uri(uri)?;
        let text = self.line_text(&path, start.line as usize).unwrap_or_default();
        Some((path, start.line + 1, char_column(&text, start.character) + 1, text.trim().to_string()))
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

/// A symbol a document declares, and where its name starts.
#[derive(Debug, PartialEq)]
struct DeclaredSymbol {
    name: String,
    kind: SymbolKind,
    position: Position,
}

/// The symbols of a document symbol answer, nested ones included, in the order of the file.
fn declared(symbols: DocumentSymbolResponse) -> Vec<DeclaredSymbol> {
    let mut declared = Vec::new();
    match symbols {
        DocumentSymbolResponse::Flat(flat) => {
            declared.extend(flat.into_iter().map(|s| DeclaredSymbol { name: s.name, kind: s.kind, position: s.location.range.start }));
        }
        DocumentSymbolResponse::Nested(nested) => flatten(nested, &mut declared),
    }
    declared.sort_by_key(|s| (s.position.line, s.position.character));
    declared
}

/// `nested` and their children, depth first, into `declared`.
fn flatten(nested: Vec<DocumentSymbol>, declared: &mut Vec<DeclaredSymbol>) {
    for symbol in nested {
        declared.push(DeclaredSymbol { name: symbol.name, kind: symbol.kind, position: symbol.selection_range.start });
        flatten(symbol.children.unwrap_or_default(), declared);
    }
}

/// Whether editors count the references of a symbol of `kind`: types and the members
/// other code calls, as Visual Studio does, not fields, variables or namespaces.
fn counts_references(kind: SymbolKind) -> bool {
    matches!(
        kind,
        SymbolKind::CLASS
            | SymbolKind::INTERFACE
            | SymbolKind::STRUCT
            | SymbolKind::ENUM
            | SymbolKind::METHOD
            | SymbolKind::FUNCTION
            | SymbolKind::CONSTRUCTOR
            | SymbolKind::PROPERTY
            | SymbolKind::EVENT
    )
}

#[cfg(test)]
mod tests {
    use lsp_types::{DocumentSymbolResponse, SymbolKind};
    use serde_json::json;

    use super::{counts_references, declared};

    #[test]
    fn nested_and_flat_symbols_read_as_one_list_in_file_order() {
        let range = |line: u32| json!({ "start": { "line": line, "character": 4 }, "end": { "line": line, "character": 9 } });
        let method = json!({ "name": "Run", "kind": 6, "range": range(3), "selectionRange": range(3) });
        let class = json!({ "name": "App", "kind": 5, "range": range(1), "selectionRange": range(1), "children": [method] });
        let nested = declared(serde_json::from_value::<DocumentSymbolResponse>(json!([class])).unwrap());
        assert_eq!(nested.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["App", "Run"]);
        assert_eq!(nested[1].position.line, 3);
        let flat = json!([
            { "name": "Run", "kind": 6, "location": { "uri": "file:///src/App.cs", "range": range(3) } },
            { "name": "App", "kind": 5, "location": { "uri": "file:///src/App.cs", "range": range(1) } },
        ]);
        assert_eq!(declared(serde_json::from_value::<DocumentSymbolResponse>(flat).unwrap()), nested);
    }

    #[test]
    fn types_and_members_have_their_references_counted_fields_do_not() {
        assert!(counts_references(SymbolKind::CLASS));
        assert!(counts_references(SymbolKind::METHOD));
        assert!(!counts_references(SymbolKind::FIELD));
        assert!(!counts_references(SymbolKind::VARIABLE));
        assert!(!counts_references(SymbolKind::NAMESPACE));
    }
}
