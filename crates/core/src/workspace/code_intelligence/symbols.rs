//! The symbols of the code as agents read them, from the project's language
//! server: a file's outline, the project's symbols by name, and what the symbol
//! at a place is (hover). Lines and columns are one-based, columns in characters.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};

use lsp_types::{DocumentSymbol, DocumentSymbolResponse, OneOf, Position, SymbolInformation, SymbolKind, WorkspaceSymbol};

use crate::language_server::{char_column, path_from_uri};
use crate::workspace::Workspace;

/// A symbol a file declares, with the symbols declared inside it.
pub struct OutlineSymbol {
    pub name: String,
    pub kind: SymbolKind,
    /// What the server adds to the name, such as a signature or a type.
    pub detail: Option<String>,
    /// Where its name is.
    pub line: u32,
    pub column: u32,
    /// The last line of its declaration, body included.
    pub end_line: u32,
    pub children: Vec<OutlineSymbol>,
}

/// A symbol of the project found by its name.
pub struct FoundSymbol {
    pub name: String,
    pub kind: SymbolKind,
    /// The symbol it is declared in, such as its type.
    pub container: Option<String>,
    pub path: PathBuf,
    /// Where it is; `None` when the server gave only its file.
    pub line: Option<u32>,
    pub column: Option<u32>,
}

impl Workspace {
    /// For agents: the symbols `path` declares, as the server knows them now.
    pub fn outline_of(&self, path: &Path) -> anyhow::Result<impl Future<Output = anyhow::Result<DocumentSymbolResponse>> + use<>> {
        Ok(self.running_server()?.document_symbols(path))
    }

    /// The outline of `path` as agents read it.
    pub fn describe_outline(&self, path: &Path, symbols: DocumentSymbolResponse) -> Vec<OutlineSymbol> {
        let text = self.file_text(path).map(|(text, _)| text).unwrap_or_default();
        let lines: Vec<&str> = text.split('\n').collect();
        match symbols {
            DocumentSymbolResponse::Nested(symbols) => symbols.into_iter().map(|symbol| nested_symbol(symbol, &lines)).collect(),
            DocumentSymbolResponse::Flat(symbols) => symbols.into_iter().map(|symbol| flat_symbol(symbol, &lines)).collect(),
        }
    }

    /// For agents: what the symbol at `line` and `column` of `path` is, as text.
    pub fn hover_at(&self, path: &Path, line: usize, column: usize) -> anyhow::Result<impl Future<Output = anyhow::Result<Option<String>>> + use<>> {
        let position = self.protocol_position(path, line, column)?;
        Ok(self.running_server()?.hover(path, position))
    }

    /// For agents: the project's symbols whose name matches `query`.
    pub fn symbols_matching(&self, query: &str) -> anyhow::Result<impl Future<Output = anyhow::Result<Vec<WorkspaceSymbol>>> + use<>> {
        Ok(self.running_server()?.workspace_symbols(query))
    }

    /// Found symbols as agents read them; those outside files are left out.
    pub fn describe_found_symbols(&self, symbols: Vec<WorkspaceSymbol>) -> Vec<FoundSymbol> {
        let mut texts: HashMap<PathBuf, String> = HashMap::new();
        symbols
            .into_iter()
            .filter_map(|symbol| {
                let (uri, start) = match &symbol.location {
                    OneOf::Left(location) => (&location.uri, Some(location.range.start)),
                    OneOf::Right(location) => (&location.uri, None),
                };
                let path = path_from_uri(uri)?;
                let place = start.map(|start| {
                    let text = texts.entry(path.clone()).or_insert_with(|| self.file_text(&path).map(|(text, _)| text).unwrap_or_default());
                    let line = text.split('\n').nth(start.line as usize).unwrap_or_default();
                    place(line, start)
                });
                Some(FoundSymbol {
                    name: symbol.name,
                    kind: symbol.kind,
                    container: symbol.container_name.filter(|c| !c.is_empty()),
                    line: place.map(|(line, _)| line),
                    column: place.map(|(_, column)| column),
                    path,
                })
            })
            .collect()
    }
}

fn nested_symbol(symbol: DocumentSymbol, lines: &[&str]) -> OutlineSymbol {
    let start = symbol.selection_range.start;
    let (line, column) = place(lines.get(start.line as usize).copied().unwrap_or_default(), start);
    OutlineSymbol {
        name: symbol.name,
        kind: symbol.kind,
        detail: symbol.detail.filter(|d| !d.is_empty()),
        line,
        column,
        end_line: symbol.range.end.line + 1,
        children: symbol.children.unwrap_or_default().into_iter().map(|child| nested_symbol(child, lines)).collect(),
    }
}

fn flat_symbol(symbol: SymbolInformation, lines: &[&str]) -> OutlineSymbol {
    let range = symbol.location.range;
    let (line, column) = place(lines.get(range.start.line as usize).copied().unwrap_or_default(), range.start);
    OutlineSymbol { name: symbol.name, kind: symbol.kind, detail: None, line, column, end_line: range.end.line + 1, children: Vec::new() }
}

/// The one-based line and column in characters of `position`, on `line`, the text there.
fn place(line: &str, position: Position) -> (u32, u32) {
    (position.line + 1, char_column(line, position.character) + 1)
}

#[cfg(test)]
mod tests {
    use lsp_types::Position;

    use super::place;

    #[test]
    fn places_are_one_based_and_count_characters() {
        assert_eq!(place("    fn é😀x()", Position::new(4, 10)), (5, 10));
        assert_eq!(place("", Position::new(0, 0)), (1, 1));
    }
}
