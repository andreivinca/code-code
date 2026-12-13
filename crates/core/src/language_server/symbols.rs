//! What the language server says of the symbols of the code: those a document
//! declares, those of the whole project matching a name, and what one is (hover).

use std::future::Future;
use std::path::Path;

use lsp_types::{DocumentSymbolResponse, Hover, HoverContents, MarkedString, OneOf, Position, WorkspaceSymbol, WorkspaceSymbolResponse};
use serde_json::{Value, json};

use super::positions::uri_from_path;
use super::server::LanguageServer;

impl LanguageServer {
    /// The symbols `path` declares, nested when the server nests them.
    pub fn document_symbols(&self, path: &Path) -> impl Future<Output = anyhow::Result<DocumentSymbolResponse>> + use<> {
        let request = uri_from_path(path).map(|uri| {
            let params = json!({ "textDocument": { "uri": uri.as_str() } });
            self.client.request("textDocument/documentSymbol", params)
        });
        async move { Ok(document_symbols(request?.await?)) }
    }

    /// The project's symbols whose name matches `query`, as the server matches it.
    pub fn workspace_symbols(&self, query: &str) -> impl Future<Output = anyhow::Result<Vec<WorkspaceSymbol>>> + use<> {
        let request = self.client.request("workspace/symbol", json!({ "query": query }));
        async move { Ok(workspace_symbols(request.await?)) }
    }

    /// What the symbol at `position` of `path` is (its signature, type and
    /// documentation), as text; `None` when there is no symbol there.
    pub fn hover(&self, path: &Path, position: Position) -> impl Future<Output = anyhow::Result<Option<String>>> + use<> {
        let request = uri_from_path(path).map(|uri| {
            let params = json!({ "textDocument": { "uri": uri.as_str() }, "position": position });
            self.client.request("textDocument/hover", params)
        });
        async move { Ok(hover_text(request?.await?)) }
    }
}

/// A document symbol answer; none when the server had nothing to say.
fn document_symbols(result: Value) -> DocumentSymbolResponse {
    serde_json::from_value::<Option<DocumentSymbolResponse>>(result).ok().flatten().unwrap_or(DocumentSymbolResponse::Nested(Vec::new()))
}

/// A workspace symbol answer, whichever of its forms the server chose.
fn workspace_symbols(result: Value) -> Vec<WorkspaceSymbol> {
    match serde_json::from_value::<Option<WorkspaceSymbolResponse>>(result) {
        Ok(Some(WorkspaceSymbolResponse::Nested(symbols))) => symbols,
        Ok(Some(WorkspaceSymbolResponse::Flat(symbols))) => symbols
            .into_iter()
            .map(|symbol| WorkspaceSymbol {
                name: symbol.name,
                kind: symbol.kind,
                tags: symbol.tags,
                container_name: symbol.container_name,
                location: OneOf::Left(symbol.location),
                data: None,
            })
            .collect(),
        Ok(None) | Err(_) => Vec::new(),
    }
}

/// The text of a hover answer, its parts separated by blank lines; `None` when it is empty.
fn hover_text(result: Value) -> Option<String> {
    let hover = serde_json::from_value::<Option<Hover>>(result).ok().flatten()?;
    let parts: Vec<String> = match hover.contents {
        HoverContents::Markup(markup) => vec![markup.value],
        HoverContents::Scalar(marked) => vec![marked_text(marked)],
        HoverContents::Array(marked) => marked.into_iter().map(marked_text).collect(),
    };
    let text = parts.iter().map(|p| p.trim()).filter(|p| !p.is_empty()).collect::<Vec<_>>().join("\n\n");
    (!text.is_empty()).then_some(text)
}

fn marked_text(marked: MarkedString) -> String {
    match marked {
        MarkedString::String(text) => text,
        MarkedString::LanguageString(code) => code.value,
    }
}

#[cfg(test)]
mod tests {
    use lsp_types::{DocumentSymbolResponse, OneOf};
    use serde_json::json;

    use super::{document_symbols, hover_text, workspace_symbols};

    #[test]
    fn hover_reads_as_text_whichever_form_it_takes() {
        assert_eq!(hover_text(json!({ "contents": { "kind": "markdown", "value": "```rust\nfn main()\n```" } })).as_deref(), Some("```rust\nfn main()\n```"));
        assert_eq!(hover_text(json!({ "contents": [{ "language": "csharp", "value": "int x" }, "A number. "] })).as_deref(), Some("int x\n\nA number."));
        assert_eq!(hover_text(json!({ "contents": "" })), None);
        assert_eq!(hover_text(json!(null)), None);
    }

    #[test]
    fn flat_workspace_symbols_keep_their_location() {
        let range = json!({ "start": { "line": 3, "character": 4 }, "end": { "line": 3, "character": 9 } });
        let flat = json!([{ "name": "Greet", "kind": 6, "location": { "uri": "file:///src/A.cs", "range": range }, "containerName": "Greeter" }]);
        let symbols = workspace_symbols(flat);
        assert_eq!(symbols[0].container_name.as_deref(), Some("Greeter"));
        assert!(matches!(&symbols[0].location, OneOf::Left(location) if location.range.start.line == 3));
        let nested = json!([{ "name": "Greeter", "kind": 5, "location": { "uri": "file:///src/A.cs" } }]);
        assert!(matches!(&workspace_symbols(nested)[0].location, OneOf::Right(_)));
        assert!(workspace_symbols(json!(null)).is_empty());
    }

    #[test]
    fn no_document_symbols_read_as_an_empty_outline() {
        assert!(matches!(document_symbols(json!(null)), DocumentSymbolResponse::Nested(symbols) if symbols.is_empty()));
    }
}
