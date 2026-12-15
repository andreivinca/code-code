//! A project's language server: starting it on the project, keeping it told
//! what the open documents hold, and asking it where symbols are defined.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::future::Future;
use std::hash::{Hash as _, Hasher as _};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

use lsp_types::{GotoDefinitionResponse, Location, LocationLink, Position};
use serde_json::{Value, json};
use smol::channel::Receiver;

use super::client::{LspClient, Notification};
use super::positions::uri_from_path;

/// Which language server a project has, and how it starts; its plugin says.
pub struct LanguageServerSpec {
    /// The language it is for, as the status bar names it (`C#`).
    pub name: &'static str,
    /// The `languageId` of a file it reads (`csharp`, `typescriptreact`); `None` for
    /// the files it does not read.
    pub language_id: fn(&Path) -> Option<&'static str>,
    /// The server, when it is installed.
    pub find: fn() -> Option<PathBuf>,
    /// The server, installed first when it is not. Blocks, so the engine calls it off the UI thread.
    pub install: fn() -> anyhow::Result<PathBuf>,
    pub args: &'static [&'static str],
    /// The folder it works in.
    pub root: PathBuf,
    /// Notifications to send after the handshake, such as Roslyn's `solution/open`.
    pub open: Vec<(&'static str, Value)>,
    /// The notification it sends once the project has loaded, if it sends one;
    /// until then its answers may miss symbols.
    pub loaded: Option<&'static str>,
}

pub struct LanguageServer {
    pub(super) client: LspClient,
    language_id: fn(&Path) -> Option<&'static str>,
    /// The text of each open document as the server was last handed it.
    open: RefCell<HashMap<PathBuf, HandedText>>,
    /// Whether the server answers a file's problems when asked (`textDocument/diagnostic`).
    answers_diagnostics: Cell<bool>,
    /// When it was last handed a text.
    last_handed: Cell<Option<Instant>>,
    /// Whether the server wants to hear that a file was saved (`textDocument/didSave`).
    hears_saves: Cell<bool>,
    /// Whether the server fills in a code action's changes only when asked (`codeAction/resolve`).
    pub(super) resolves_code_actions: Cell<bool>,
}

/// The text of an open document as the server was last handed it.
struct HandedText {
    /// The server orders changes by it.
    version: i32,
    /// The hash of the text, to tell whether a text differs from it.
    hash: u64,
    /// When it was handed.
    at: Instant,
}

impl LanguageServer {
    /// Start the language server `program` of `spec`. The receiver yields what it
    /// reports by itself and closes when it exits.
    pub fn start(program: &Path, spec: &LanguageServerSpec) -> anyhow::Result<(Self, Receiver<Notification>)> {
        let (client, notifications) = LspClient::start(program, spec.args)?;
        Ok((Self { client, language_id: spec.language_id, open: RefCell::new(HashMap::new()), answers_diagnostics: Cell::new(false), last_handed: Cell::new(None), hears_saves: Cell::new(false), resolves_code_actions: Cell::new(false) }, notifications))
    }

    /// The handshake in `root`, then the notifications that open the project.
    /// Documents can be opened once this has finished.
    pub fn initialize(self: &Rc<Self>, root: &Path, open: Vec<(&'static str, Value)>) -> impl Future<Output = anyhow::Result<()>> + use<> {
        let server = self.clone();
        let root = root.to_path_buf();
        async move {
            let root_uri = uri_from_path(&root)?;
            let params = json!({
                "processId": std::process::id(),
                "clientInfo": { "name": "code-code", "version": env!("CARGO_PKG_VERSION") },
                "rootUri": root_uri.as_str(),
                "workspaceFolders": [{ "uri": root_uri.as_str(), "name": crate::paths::file_name(&root) }],
                "capabilities": {
                    "general": { "positionEncodings": ["utf-16"] },
                    "window": { "workDoneProgress": true },
                    "textDocument": {
                        "synchronization": { "dynamicRegistration": false, "didSave": true },
                        "publishDiagnostics": { "relatedInformation": false, "versionSupport": true },
                        "diagnostic": { "dynamicRegistration": false, "relatedDocumentSupport": false },
                        "definition": { "dynamicRegistration": false, "linkSupport": true },
                        "implementation": { "dynamicRegistration": false, "linkSupport": true },
                        "references": { "dynamicRegistration": false },
                        "documentSymbol": { "dynamicRegistration": false, "hierarchicalDocumentSymbolSupport": true },
                        "hover": { "dynamicRegistration": false, "contentFormat": ["plaintext", "markdown"] },
                        "rename": { "dynamicRegistration": false, "prepareSupport": false },
                        "codeAction": {
                            "dynamicRegistration": false,
                            "codeActionLiteralSupport": { "codeActionKind": { "valueSet": CODE_ACTION_KINDS } },
                            "isPreferredSupport": true,
                            "dataSupport": true,
                            "resolveSupport": { "properties": ["edit"] },
                        },
                    },
                    "workspace": {
                        "workspaceEdit": { "documentChanges": true },
                        "symbol": { "dynamicRegistration": false },
                        "didChangeWatchedFiles": { "dynamicRegistration": false },
                    },
                },
            });
            let answer = server.client.request("initialize", params).await?;
            server.answers_diagnostics.set(!answer["capabilities"]["diagnosticProvider"].is_null());
            let save = &answer["capabilities"]["textDocumentSync"]["save"];
            server.hears_saves.set(save.is_object() || save.as_bool() == Some(true));
            server.resolves_code_actions.set(answer["capabilities"]["codeActionProvider"]["resolveProvider"].as_bool() == Some(true));
            server.client.notify("initialized", json!({}));
            for (method, params) in open {
                server.client.notify(method, params);
            }
            Ok(())
        }
    }

    /// The server's copy of `path` holds `text` now: opened, or changed. A text it
    /// holds already is not sent again. Returns whether it was sent.
    pub fn set_text(&self, path: &Path, text: &str) -> bool {
        self.hand(path, text, false)
    }

    /// Hand the server the `text` of `path` as a change even when it holds it
    /// already, so that it looks at the file again: what the file uses changed.
    pub fn look_again(&self, path: &Path, text: &str) {
        self.hand(path, text, true);
    }

    /// Hand the server the `text` of `path`: opened, or changed; one it holds
    /// already only when `again` is set. Returns whether it was handed.
    fn hand(&self, path: &Path, text: &str, again: bool) -> bool {
        let Ok(uri) = uri_from_path(path) else {
            return false;
        };
        let hash = text_hash(text);
        let mut open = self.open.borrow_mut();
        match open.get_mut(path) {
            Some(handed) => {
                if handed.hash == hash && !again {
                    return false;
                }
                handed.version += 1;
                handed.hash = hash;
                handed.at = Instant::now();
                self.last_handed.set(Some(handed.at));
                let document = json!({ "uri": uri.as_str(), "version": handed.version });
                self.client.notify("textDocument/didChange", json!({ "textDocument": document, "contentChanges": [{ "text": text }] }));
            }
            None => {
                let Some(language_id) = (self.language_id)(path) else {
                    return false;
                };
                let at = Instant::now();
                self.last_handed.set(Some(at));
                open.insert(path.to_path_buf(), HandedText { version: 1, hash, at });
                let document = json!({ "uri": uri.as_str(), "languageId": language_id, "version": 1, "text": text });
                self.client.notify("textDocument/didOpen", json!({ "textDocument": document }));
            }
        }
        true
    }

    /// The text the server holds of the open file `path` is what the disk holds
    /// now: saved, or read again. A server that wants to hear of it does, and may
    /// check the code further then, as rust-analyzer does with `cargo check`.
    pub fn saved(&self, path: &Path) {
        if !self.hears_saves.get() || !self.open.borrow().contains_key(path) {
            return;
        }
        if let Ok(uri) = uri_from_path(path) {
            self.client.notify("textDocument/didSave", json!({ "textDocument": { "uri": uri.as_str() } }));
        }
    }

    /// `path` is no longer open; the server reads it from the disk again.
    pub fn close(&self, path: &Path) {
        if self.open.borrow_mut().remove(path).is_none() {
            return;
        }
        if let Ok(uri) = uri_from_path(path) {
            self.client.notify("textDocument/didClose", json!({ "textDocument": { "uri": uri.as_str() } }));
        }
    }

    /// Files changed on the disk: `modified` ones hold another text, `restructured`
    /// ones were created, removed or renamed. The server hears of those it does not
    /// have open, to read them again; an open file's text is the one it was handed.
    /// Returns whether a file it reads was among them: what it said of the open
    /// files may no longer hold.
    pub fn disk_changed<'a>(&self, modified: impl IntoIterator<Item = &'a PathBuf>, restructured: impl IntoIterator<Item = &'a PathBuf>) -> bool {
        let changed = modified.into_iter().map(|path| (path, FILE_CHANGED));
        let moved = restructured.into_iter().map(|path| match path.exists() {
            true => (path, FILE_CREATED),
            false => (path, FILE_DELETED),
        });
        let open = self.open.borrow();
        let told: Vec<(&PathBuf, u8)> = changed.chain(moved).filter(|(path, _)| !open.contains_key(*path)).collect();
        let changes: Vec<Value> =
            told.iter().filter_map(|(path, kind)| Some(json!({ "uri": uri_from_path(path).ok()?.as_str(), "type": kind }))).collect();
        if changes.is_empty() {
            return false;
        }
        self.client.notify("workspace/didChangeWatchedFiles", json!({ "changes": changes }));
        told.iter().any(|(path, _)| (self.language_id)(path).is_some())
    }

    /// The version of the text of `path` the server was last handed; `None` for a
    /// file that is not open with it.
    pub fn version(&self, path: &Path) -> Option<i32> {
        self.open.borrow().get(path).map(|handed| handed.version)
    }

    /// The files open with the server, the one handed longest ago first.
    pub fn open_paths(&self) -> Vec<PathBuf> {
        let open = self.open.borrow();
        let mut paths: Vec<(&PathBuf, Instant)> = open.iter().map(|(path, handed)| (path, handed.at)).collect();
        paths.sort_by_key(|(_, at)| *at);
        paths.into_iter().map(|(path, _)| path.clone()).collect()
    }

    /// When the server was last handed a text, opened or changed.
    pub fn last_handed(&self) -> Option<Instant> {
        self.last_handed.get()
    }

    /// Whether the server answers a file's problems when asked
    /// (`textDocument/diagnostic`), as Roslyn does, rather than only reporting them.
    pub fn answers_diagnostics(&self) -> bool {
        self.answers_diagnostics.get()
    }

    /// Where the symbol at `position` of `path` is defined (several places for a
    /// partial type; none when there is no symbol there).
    pub fn definitions(&self, path: &Path, position: Position) -> impl Future<Output = anyhow::Result<Vec<LocationLink>>> + use<> {
        let request = uri_from_path(path).map(|uri| {
            let params = json!({ "textDocument": { "uri": uri.as_str() }, "position": position });
            self.client.request("textDocument/definition", params)
        });
        async move { Ok(location_links(request?.await?)) }
    }

    /// What implements the symbol at `position` of `path`: the types that implement an
    /// interface or derive from a class, the members that implement or override a member.
    pub fn implementations(&self, path: &Path, position: Position) -> impl Future<Output = anyhow::Result<Vec<LocationLink>>> + use<> {
        let request = uri_from_path(path).map(|uri| {
            let params = json!({ "textDocument": { "uri": uri.as_str() }, "position": position });
            self.client.request("textDocument/implementation", params)
        });
        async move { Ok(location_links(request?.await?)) }
    }

    /// Where the symbol at `position` of `path` is used, its declaration too when
    /// `include_declaration` is set.
    pub fn references(&self, path: &Path, position: Position, include_declaration: bool) -> impl Future<Output = anyhow::Result<Vec<Location>>> + use<> {
        let request = uri_from_path(path).map(|uri| {
            let params = json!({
                "textDocument": { "uri": uri.as_str() },
                "position": position,
                "context": { "includeDeclaration": include_declaration },
            });
            self.client.request("textDocument/references", params)
        });
        async move { Ok(serde_json::from_value::<Option<Vec<Location>>>(request?.await?).ok().flatten().unwrap_or_default()) }
    }
}

/// The kinds of code actions the IDE takes: every quick fix, refactoring and source action.
const CODE_ACTION_KINDS: [&str; 8] = ["", "quickfix", "refactor", "refactor.extract", "refactor.inline", "refactor.rewrite", "source", "source.organizeImports"];

/// What happened to a file on the disk, as `workspace/didChangeWatchedFiles` numbers it.
const FILE_CREATED: u8 = 1;
const FILE_CHANGED: u8 = 2;
const FILE_DELETED: u8 = 3;

/// The hash a text is told apart by.
fn text_hash(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// A definition answer, whichever of its forms the server chose, as links.
fn location_links(result: Value) -> Vec<LocationLink> {
    match serde_json::from_value::<Option<GotoDefinitionResponse>>(result) {
        Ok(Some(GotoDefinitionResponse::Scalar(location))) => vec![link(location)],
        Ok(Some(GotoDefinitionResponse::Array(locations))) => locations.into_iter().map(link).collect(),
        Ok(Some(GotoDefinitionResponse::Link(links))) => links,
        Ok(None) | Err(_) => Vec::new(),
    }
}

fn link(location: lsp_types::Location) -> LocationLink {
    LocationLink { origin_selection_range: None, target_uri: location.uri, target_range: location.range, target_selection_range: location.range }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::location_links;

    #[test]
    fn every_form_of_answer_reads_as_links() {
        let range = json!({ "start": { "line": 6, "character": 23 }, "end": { "line": 6, "character": 26 } });
        let location = json!({ "uri": "file:///src/Program.cs", "range": range });
        assert_eq!(location_links(location.clone()).len(), 1);
        assert_eq!(location_links(json!([location.clone(), location]))[1].target_selection_range.start.line, 6);
        let link = json!({ "targetUri": "file:///src/A.cs", "targetRange": range, "targetSelectionRange": range });
        assert_eq!(location_links(json!([link]))[0].target_uri.as_str(), "file:///src/A.cs");
        assert!(location_links(json!(null)).is_empty());
    }
}
