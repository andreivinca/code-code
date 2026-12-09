//! C# code intelligence: the workspace's Roslyn language server, which starts
//! with the first C# document, the documents it is kept told about, and Go to
//! Definition (F12, Ctrl+click) in the editors and for agents.

use std::cell::RefCell;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::component::input::{DefinitionProvider, EditorState, Position, Rope, RopeExt, ShowDocumentHandler};
use gpui_kit::*;
use lsp_types::LocationLink;
use serde_json::{Value, json};

use super::Workspace;
use crate::document;
use crate::language_server::{self, Notification, PROJECTS_LOADED, RoslynServer, char_column, path_from_uri, utf16_column};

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

/// The workspace's server, shared with its editors' definition providers.
pub(super) type SharedServer = Rc<RefCell<ServerState>>;

/// Go to Definition for one C# editor.
struct Definitions {
    server: SharedServer,
    path: PathBuf,
}

impl DefinitionProvider for Definitions {
    fn definitions(&self, text: &Rope, offset: usize, _: &mut Window, cx: &mut App) -> Task<anyhow::Result<Vec<LocationLink>>> {
        let Some(server) = self.server.borrow().server() else {
            return Task::ready(Ok(Vec::new()));
        };
        let point = text.offset_to_point(offset);
        let line = text.slice_line(point.row).to_string();
        let position = Position::new(point.row as u32, utf16_column(&line, point.column));
        let request = server.definitions(&self.path, position);
        cx.spawn(async move |_| request.await)
    }
}

/// Whether `path` is a document the C# language server reads.
pub(super) fn is_csharp(path: &Path) -> bool {
    document::language_for(path) == "csharp"
}

impl Workspace {
    /// Give a C# editor showing `path` Go to Definition, and start the language
    /// server the first time (or tell the running one about the document). Only
    /// a .NET solution has one.
    pub(super) fn attach_csharp(&mut self, editor: &Entity<EditorState>, path: &Path, cx: &mut Context<Self>) {
        if self.solution().is_none() {
            return;
        }
        let definitions = Rc::new(Definitions { server: self.csharp.clone(), path: path.to_path_buf() });
        let show_document = self.show_document_handler(cx);
        editor.update(cx, |state, _| {
            let lsp = state.lsp_mut();
            lsp.definition_provider = Some(definitions);
            lsp.show_document = Some(show_document);
        });
        let server = self.csharp.borrow().server();
        match server {
            Some(server) => server.set_text(path, &editor.read(cx).value()),
            None => self.start_csharp_server(cx),
        }
    }

    /// The server's copy of a C# document follows its editor.
    pub(super) fn csharp_text_changed(&self, editor: &Entity<EditorState>, cx: &App) {
        let Some(server) = self.csharp.borrow().server() else { return };
        let Some(doc) = self.docs.iter().find(|d| d.editor() == Some(editor)) else { return };
        if is_csharp(&doc.path) {
            server.set_text(&doc.path, &editor.read(cx).value());
        }
    }

    /// A document's file moved from `from` to `to`: the server forgets the old
    /// path, and the editor goes on as a C# editor only if it still shows one.
    pub(super) fn csharp_doc_moved(&mut self, editor: &Entity<EditorState>, from: &Path, to: &Path, cx: &mut Context<Self>) {
        self.csharp_doc_closed(from);
        if is_csharp(to) {
            self.attach_csharp(editor, to, cx);
        } else {
            editor.update(cx, |state, _| {
                let lsp = state.lsp_mut();
                lsp.definition_provider = None;
                lsp.show_document = None;
            });
        }
    }

    /// The document at `path` closed; the server reads that file from the disk again.
    pub(super) fn csharp_doc_closed(&self, path: &Path) {
        if let Some(server) = self.csharp.borrow().server() {
            server.close(path);
        }
    }

    /// Follow a Go to Definition into the editor: the workspace opens the file, as
    /// the editor itself can only move within its own text. Deferred, as the
    /// editor asking is still being updated.
    fn show_document_handler(&self, cx: &mut Context<Self>) -> ShowDocumentHandler {
        let workspace = cx.weak_entity();
        Rc::new(move |params, window, cx| {
            let Some(path) = path_from_uri(&params.uri) else {
                return false;
            };
            let position = params.selection.map(|range| range.start).unwrap_or_default();
            let workspace = workspace.clone();
            window.defer(cx, move |window, cx| {
                let _ = workspace.update(cx, |this, cx| this.show_definition(&path, position, window, cx));
            });
            true
        })
    }

    /// Open `path` with the caret at `position`, a protocol position (UTF-16 columns).
    fn show_definition(&mut self, path: &Path, position: Position, window: &mut Window, cx: &mut Context<Self>) {
        self.open_file(path, true, window, cx);
        let Some(doc) = self.docs.active().filter(|d| !d.is_diff() && crate::paths::same_path(&d.path, path)) else {
            return;
        };
        let Some(editor) = doc.editor().cloned() else { return };
        editor.update(cx, |state, cx| {
            let line = state.text().slice_line(position.line as usize).to_string();
            let character = char_column(&line, position.character);
            state.set_cursor_position(Position::new(position.line, character), window, cx);
        });
    }

    /// Install (the first time) and start the language server on the solution, in the background.
    fn start_csharp_server(&mut self, cx: &mut Context<Self>) {
        if !matches!(*self.csharp.borrow(), ServerState::Off) {
            return;
        }
        let Some(solution) = self.solution().cloned() else { return };
        *self.csharp.borrow_mut() = ServerState::Starting;
        if language_server::find_roslyn().is_none() {
            self.set_status("Installing the C# language server, only this once...", cx);
        }
        let install = cx.background_spawn(async { language_server::ensure_roslyn() });
        cx.spawn(async move |this, cx| {
            let started = install.await.and_then(|program| RoslynServer::start(&program));
            let (server, notifications) = match started {
                Ok(started) => started,
                Err(error) => {
                    let _ = this.update(cx, |this, cx| this.csharp_server_failed(error, cx));
                    return;
                }
            };
            let server = Rc::new(server);
            cx.spawn({
                let this = this.clone();
                async move |cx| {
                    while let Ok(notification) = notifications.recv().await {
                        if this.update(cx, |this, cx| this.on_csharp_notification(notification, cx)).is_err() {
                            return;
                        }
                    }
                }
            })
            .detach();
            let initialized = server.initialize(&solution.path).await;
            let _ = this.update(cx, |this, cx| match initialized {
                Ok(()) => this.csharp_server_ready(server, cx),
                Err(error) => this.csharp_server_failed(error, cx),
            });
        })
        .detach();
    }

    /// Hand the running server the C# documents open now.
    fn csharp_server_ready(&mut self, server: Rc<RoslynServer>, cx: &mut Context<Self>) {
        if !matches!(*self.csharp.borrow(), ServerState::Starting) {
            return;
        }
        for doc in self.docs.iter().filter(|d| is_csharp(&d.path)) {
            if let Some(editor) = doc.editor() {
                server.set_text(&doc.path, &editor.read(cx).value());
            }
        }
        *self.csharp.borrow_mut() = ServerState::Running { server, loaded: false };
        self.set_status("Loading the C# projects...", cx);
    }

    fn csharp_server_failed(&mut self, error: anyhow::Error, cx: &mut Context<Self>) {
        let message = format!("C# code intelligence is off: {error:#}");
        *self.csharp.borrow_mut() = ServerState::Failed(message.clone());
        self.set_status(message, cx);
    }

    fn on_csharp_notification(&mut self, notification: Notification, cx: &mut Context<Self>) {
        if notification.method != PROJECTS_LOADED {
            return;
        }
        if let ServerState::Running { loaded, .. } = &mut *self.csharp.borrow_mut() {
            *loaded = true;
        }
        self.set_status("Ready", cx);
    }

    /// End the language server; it starts again with the next C# document.
    pub(super) fn stop_csharp_server(&mut self) {
        *self.csharp.borrow_mut() = ServerState::Off;
    }

    /// For agents: start the language server, unless it runs already, to look up
    /// symbols of `path`.
    pub fn start_csharp_for(&mut self, path: &Path, cx: &mut Context<Self>) -> anyhow::Result<()> {
        anyhow::ensure!(path.is_file(), "No such file: {}", path.display());
        anyhow::ensure!(is_csharp(path), "Go to definition works in C# files; {} is not one", path.display());
        anyhow::ensure!(self.solution().is_some(), "Go to definition needs a .NET solution; this project is a folder");
        if matches!(*self.csharp.borrow(), ServerState::Failed(_)) {
            *self.csharp.borrow_mut() = ServerState::Off;
        }
        self.start_csharp_server(cx);
        Ok(())
    }

    /// Whether there is nothing to wait for before asking the language server:
    /// it has loaded the solution, or it failed.
    pub fn csharp_settled(&self) -> bool {
        matches!(*self.csharp.borrow(), ServerState::Running { loaded: true, .. } | ServerState::Failed(_))
    }

    /// For agents: where the symbol at `line` and `column` (one-based, the column
    /// in characters) of `path` is defined. Answers what the server knows now.
    pub fn definitions_at(&self, path: &Path, line: usize, column: usize, cx: &App) -> anyhow::Result<impl Future<Output = anyhow::Result<Vec<LocationLink>>> + use<>> {
        anyhow::ensure!(line > 0 && column > 0, "Lines and columns start at 1");
        let server = match &*self.csharp.borrow() {
            ServerState::Running { server, .. } => server.clone(),
            ServerState::Failed(message) => anyhow::bail!("{message}"),
            ServerState::Off | ServerState::Starting => anyhow::bail!("The C# language server is still starting; try again in a moment"),
        };
        let row = line - 1;
        let text = self.line_text(path, row, cx).ok_or_else(|| anyhow::anyhow!("{} has no line {line}", path.display()))?;
        let byte_column = text.char_indices().nth(column - 1).map_or(text.len(), |(i, _)| i);
        Ok(server.definitions(path, Position::new(row as u32, utf16_column(&text, byte_column))))
    }

    /// Definitions as agents read them: file, one-based line and column (in
    /// characters), and the text of that line.
    pub fn definitions_json(&self, links: &[LocationLink], cx: &App) -> Value {
        let definitions: Vec<Value> = links
            .iter()
            .filter_map(|link| {
                let path = path_from_uri(&link.target_uri)?;
                let start = link.target_selection_range.start;
                let text = self.line_text(&path, start.line as usize, cx).unwrap_or_default();
                Some(json!({
                    "path": path,
                    "line": start.line + 1,
                    "column": char_column(&text, start.character) + 1,
                    "text": text.trim(),
                }))
            })
            .collect();
        json!({ "definitions": definitions })
    }

    /// Line `row` (zero-based) of `path`: as its editor holds it when it is open, else from the disk.
    fn line_text(&self, path: &Path, row: usize, cx: &App) -> Option<String> {
        let open = self.docs.iter().find(|d| !d.is_diff() && crate::paths::same_path(&d.path, path)).and_then(|d| d.editor());
        let text = match open {
            Some(editor) => editor.read(cx).value().to_string(),
            None => document::load(path).ok()?.0,
        };
        text.split('\n').nth(row).map(str::to_string)
    }
}
