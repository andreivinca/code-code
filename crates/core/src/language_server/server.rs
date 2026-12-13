//! A project's language server: starting it on the project, keeping it told
//! what the open documents hold, and asking it where symbols are defined.

use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::rc::Rc;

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
    /// The version of each open document's text; the server orders changes by it.
    versions: RefCell<HashMap<PathBuf, i32>>,
}

impl LanguageServer {
    /// Start the language server `program` of `spec`. The receiver yields what it
    /// reports by itself and closes when it exits.
    pub fn start(program: &Path, spec: &LanguageServerSpec) -> anyhow::Result<(Self, Receiver<Notification>)> {
        let (client, notifications) = LspClient::start(program, spec.args)?;
        Ok((Self { client, language_id: spec.language_id, versions: RefCell::new(HashMap::new()) }, notifications))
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
                        "synchronization": { "dynamicRegistration": false },
                        "definition": { "dynamicRegistration": false, "linkSupport": true },
                        "references": { "dynamicRegistration": false },
                        "documentSymbol": { "dynamicRegistration": false, "hierarchicalDocumentSymbolSupport": true },
                        "hover": { "dynamicRegistration": false, "contentFormat": ["plaintext", "markdown"] },
                    },
                    "workspace": {
                        "symbol": { "dynamicRegistration": false },
                    },
                },
            });
            server.client.request("initialize", params).await?;
            server.client.notify("initialized", json!({}));
            for (method, params) in open {
                server.client.notify(method, params);
            }
            Ok(())
        }
    }

    /// The server's copy of `path` holds `text` now: opened, or changed.
    pub fn set_text(&self, path: &Path, text: &str) {
        let Ok(uri) = uri_from_path(path) else {
            return;
        };
        let mut versions = self.versions.borrow_mut();
        match versions.get_mut(path) {
            Some(version) => {
                *version += 1;
                let document = json!({ "uri": uri.as_str(), "version": *version });
                self.client.notify("textDocument/didChange", json!({ "textDocument": document, "contentChanges": [{ "text": text }] }));
            }
            None => {
                let Some(language_id) = (self.language_id)(path) else {
                    return;
                };
                versions.insert(path.to_path_buf(), 1);
                let document = json!({ "uri": uri.as_str(), "languageId": language_id, "version": 1, "text": text });
                self.client.notify("textDocument/didOpen", json!({ "textDocument": document }));
            }
        }
    }

    /// `path` is no longer open; the server reads it from the disk again.
    pub fn close(&self, path: &Path) {
        if self.versions.borrow_mut().remove(path).is_none() {
            return;
        }
        if let Ok(uri) = uri_from_path(path) {
            self.client.notify("textDocument/didClose", json!({ "textDocument": { "uri": uri.as_str() } }));
        }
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
