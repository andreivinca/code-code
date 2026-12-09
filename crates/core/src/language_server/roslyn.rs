//! The Roslyn language server of one solution: starting it on the solution,
//! keeping it told what the open documents hold, and asking it where symbols
//! are defined.

use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use lsp_types::{GotoDefinitionResponse, LocationLink, Position};
use serde_json::{Value, json};
use smol::channel::Receiver;

use super::client::{LspClient, Notification};
use super::positions::uri_from_path;
use crate::paths::extension;

/// What the server sends once the solution's projects have loaded.
pub const PROJECTS_LOADED: &str = "workspace/projectInitializationComplete";

pub struct RoslynServer {
    client: LspClient,
    /// The version of each open document's text; the server orders changes by it.
    versions: RefCell<HashMap<PathBuf, i32>>,
}

impl RoslynServer {
    /// Start the language server `program`. The receiver yields what it reports
    /// by itself and closes when it exits.
    pub fn start(program: &Path) -> anyhow::Result<(Self, Receiver<Notification>)> {
        let args = ["--stdio", "--logLevel", "Warning", "--telemetryLevel", "off"];
        let (client, notifications) = LspClient::start(program, &args)?;
        Ok((Self { client, versions: RefCell::new(HashMap::new()) }, notifications))
    }

    /// The handshake, then open `solution` (a `.sln`, `.slnx` or project file).
    /// Documents can be opened once this has finished.
    pub fn initialize(self: &Rc<Self>, solution: &Path) -> impl Future<Output = anyhow::Result<()>> + use<> {
        let server = self.clone();
        let solution = solution.to_path_buf();
        async move {
            let root = uri_from_path(solution.parent().unwrap_or(&solution))?;
            let solution_uri = uri_from_path(&solution)?;
            let params = json!({
                "processId": std::process::id(),
                "clientInfo": { "name": "code-code", "version": env!("CARGO_PKG_VERSION") },
                "rootUri": root.as_str(),
                "workspaceFolders": [{ "uri": root.as_str(), "name": crate::paths::file_name(&solution) }],
                "capabilities": {
                    "general": { "positionEncodings": ["utf-16"] },
                    "textDocument": {
                        "synchronization": { "dynamicRegistration": false },
                        "definition": { "dynamicRegistration": false, "linkSupport": true },
                    },
                },
            });
            server.client.request("initialize", params).await?;
            server.client.notify("initialized", json!({}));
            match extension(&solution).as_str() {
                "sln" | "slnx" => server.client.notify("solution/open", json!({ "solution": solution_uri.as_str() })),
                _ => server.client.notify("project/open", json!({ "projects": [solution_uri.as_str()] })),
            }
            Ok(())
        }
    }

    /// The server's copy of `path` holds `text` now: opened, or changed.
    pub fn set_text(&self, path: &Path, text: &str) {
        let Ok(uri) = uri_from_path(path) else { return };
        let mut versions = self.versions.borrow_mut();
        match versions.get_mut(path) {
            Some(version) => {
                *version += 1;
                let document = json!({ "uri": uri.as_str(), "version": *version });
                self.client.notify("textDocument/didChange", json!({ "textDocument": document, "contentChanges": [{ "text": text }] }));
            }
            None => {
                versions.insert(path.to_path_buf(), 1);
                let document = json!({ "uri": uri.as_str(), "languageId": "csharp", "version": 1, "text": text });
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
