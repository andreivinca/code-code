//! Reading and changing a declaration found by its name, for agents: a method, a
//! type, a property, whole lines from where it starts to where its body ends, as
//! the language server's outline of the file places them. Lines are one-based.

use std::path::Path;

use lsp_types::{DocumentSymbol, DocumentSymbolResponse, Range, SymbolKind};

use crate::events::FrontendId;
use crate::workspace::Workspace;

/// A declaration found by its name, and the lines it spans, body included.
#[derive(Clone, Debug, PartialEq)]
pub struct SymbolSpan {
    pub name: String,
    pub kind: SymbolKind,
    pub start_line: u32,
    /// Its last line, included.
    pub end_line: u32,
}

/// What to do with a declaration's lines.
pub enum SymbolEdit {
    /// Put these lines in their place.
    Replace(String),
    /// Put these lines before them.
    InsertBefore(String),
    /// Put these lines after them.
    InsertAfter(String),
    Delete,
}

/// A declaration of an outline, with the names of those it is declared in, outermost first.
struct Declared {
    outer: Vec<String>,
    name: String,
    kind: SymbolKind,
    range: Range,
}

impl Workspace {
    /// The text of the lines of `span` in `path`, as the editor has it.
    pub fn symbol_text(&self, path: &Path, span: &SymbolSpan) -> anyhow::Result<String> {
        let (text, _) = self.file_text(path)?;
        let lines: Vec<&str> = text.split('\n').collect();
        let spanned = lines.get(span.start_line as usize - 1..span.end_line as usize);
        Ok(spanned.ok_or_else(|| anyhow::anyhow!("{} has no lines {} to {}", path.display(), span.start_line, span.end_line))?.join("\n"))
    }

    /// Do `edit` to the lines of `span` in `path`, as the editor of frontend `editor`
    /// typing it, and save the file when `save` is set. Returns the lines the new
    /// text spans; `None` once deleted.
    pub fn edit_symbol(&mut self, path: &Path, span: &SymbolSpan, edit: SymbolEdit, save: bool, editor: FrontendId) -> anyhow::Result<Option<(u32, u32)>> {
        let (text, _) = self.file_text(path)?;
        let (edited, placed) = edit_lines(&text, span, edit);
        self.write_file(path, edited, save, editor)?;
        Ok(placed)
    }
}

/// `text` with `edit` done to the lines of `span`, and the lines its new text spans.
fn edit_lines(text: &str, span: &SymbolSpan, edit: SymbolEdit) -> (String, Option<(u32, u32)>) {
    let mut lines: Vec<&str> = text.split('\n').collect();
    let (start, end) = (span.start_line as usize - 1, span.end_line as usize);
    let new_lines = |new_text: &str| -> Vec<String> { new_text.strip_suffix('\n').unwrap_or(new_text).split('\n').map(str::to_string).collect() };
    let (at, removed, added) = match &edit {
        SymbolEdit::Replace(new_text) => (start, end - start, new_lines(new_text)),
        SymbolEdit::InsertBefore(new_text) => (start, 0, new_lines(new_text)),
        SymbolEdit::InsertAfter(new_text) => (end, 0, new_lines(new_text)),
        SymbolEdit::Delete => (start, end - start, Vec::new()),
    };
    let placed = (!added.is_empty()).then(|| (at as u32 + 1, (at + added.len()) as u32));
    lines.splice(at..at + removed, added.iter().map(String::as_str));
    (lines.join("\n"), placed)
}

/// The declaration of the outline `symbols` that `name` names: its own name, after
/// the names of those it is declared in when wanted (`Orders.Place`, `Orders::place`).
/// A method's parameters and a type's generic parameters may be left out of a name.
/// When several declarations answer, `line` (one-based) picks the innermost one that
/// spans it; without it, the error lists them.
pub fn find_symbol(symbols: DocumentSymbolResponse, name: &str, line: Option<usize>) -> anyhow::Result<SymbolSpan> {
    let path: Vec<&str> = name.split("::").flat_map(|part| part.split('.')).map(str::trim).filter(|part| !part.is_empty()).collect();
    let Some((last, outer)) = path.split_last() else {
        anyhow::bail!("`symbol` names no declaration");
    };
    let mut found: Vec<Declared> =
        declarations(symbols).into_iter().filter(|declared| names(&declared.name, last) && within(&declared.outer, outer)).collect();
    if let Some(line) = line {
        let row = line.saturating_sub(1) as u32;
        found.retain(|declared| declared.range.start.line <= row && row <= declared.range.end.line);
        found.sort_by_key(|declared| declared.range.end.line - declared.range.start.line);
        found.truncate(1);
    }
    match found.as_slice() {
        [] => anyhow::bail!("No declaration named `{name}`{}; get_file_outline lists the file's", line.map(|line| format!(" spans line {line}")).unwrap_or_default()),
        [declared] => Ok(span(declared)),
        several => {
            let each: Vec<String> = several.iter().map(|declared| format!("{} at line {}", declared.name, declared.range.start.line + 1)).collect();
            anyhow::bail!("`{name}` names {} declarations ({}): give `line`, any line of the one meant", several.len(), each.join(", "))
        }
    }
}

/// The lines `declared` spans; a range that ends at the start of a line ends on the line before.
fn span(declared: &Declared) -> SymbolSpan {
    let range = declared.range;
    let end = match range.end.character == 0 && range.end.line > range.start.line {
        true => range.end.line - 1,
        false => range.end.line,
    };
    SymbolSpan { name: declared.name.clone(), kind: declared.kind, start_line: range.start.line + 1, end_line: end + 1 }
}

/// Whether the declaration `declared` (`Place(Order)`, `List<T>`, Rust's `impl Shape
/// for Circle`, which its type names) is what `wanted` names.
fn names(declared: &str, wanted: &str) -> bool {
    let bare = |name: &str| name.split(['(', '<']).next().unwrap_or(name).trim().to_string();
    declared == wanted || bare(declared) == wanted || declared.split_whitespace().last().is_some_and(|last| bare(last) == wanted)
}

/// Whether the declarations `outer` it is in hold each of `wanted`, in their order.
fn within(outer: &[String], wanted: &[&str]) -> bool {
    let mut outer = outer.iter();
    wanted.iter().all(|wanted| outer.any(|name| names(name, wanted)))
}

/// Every declaration of an outline, nested ones included.
fn declarations(symbols: DocumentSymbolResponse) -> Vec<Declared> {
    let mut found = Vec::new();
    match symbols {
        DocumentSymbolResponse::Nested(nested) => collect(nested, &[], &mut found),
        DocumentSymbolResponse::Flat(flat) => found.extend(flat.into_iter().map(|symbol| Declared {
            outer: symbol.container_name.into_iter().filter(|name| !name.is_empty()).collect(),
            name: symbol.name,
            kind: symbol.kind,
            range: symbol.location.range,
        })),
    }
    found
}

fn collect(nested: Vec<DocumentSymbol>, outer: &[String], found: &mut Vec<Declared>) {
    for symbol in nested {
        let mut inner = outer.to_vec();
        inner.push(symbol.name.clone());
        found.push(Declared { outer: outer.to_vec(), name: symbol.name, kind: symbol.kind, range: symbol.range });
        collect(symbol.children.unwrap_or_default(), &inner, found);
    }
}

#[cfg(test)]
mod tests {
    use lsp_types::{DocumentSymbolResponse, SymbolKind};
    use serde_json::json;

    use super::{SymbolEdit, SymbolSpan, edit_lines, find_symbol};

    fn outline() -> DocumentSymbolResponse {
        let range = |start: u32, end: u32| json!({ "start": { "line": start, "character": 4 }, "end": { "line": end, "character": 5 } });
        let method = |name: &str, start: u32, end: u32| json!({ "name": name, "kind": 6, "range": range(start, end), "selectionRange": range(start, start) });
        let class = |name: &str, start: u32, end: u32, children: serde_json::Value| {
            json!({ "name": name, "kind": 5, "range": range(start, end), "selectionRange": range(start, start), "children": children })
        };
        let orders = class("Orders", 2, 20, json!([method("Orders", 3, 5), method("Place(Order)", 6, 9), method("Place(Order, bool)", 10, 13)]));
        let invoices = class("Invoices<T>", 22, 30, json!([method("Place(Invoice)", 23, 26)]));
        let namespace = json!({ "name": "Shop", "kind": 3, "range": range(0, 31), "selectionRange": range(0, 0), "children": [orders, invoices] });
        serde_json::from_value(json!([namespace])).unwrap()
    }

    #[test]
    fn a_declaration_is_found_by_its_name_and_those_it_is_in() {
        let found = find_symbol(outline(), "Invoices.Place", None).unwrap();
        assert_eq!((found.name.as_str(), found.start_line, found.end_line), ("Place(Invoice)", 24, 27));
        assert_eq!(find_symbol(outline(), "Shop::Invoices", None).unwrap().kind, SymbolKind::CLASS);
    }

    #[test]
    fn a_rust_impl_block_is_named_by_its_type() {
        let range = |start: u32, end: u32| json!({ "start": { "line": start, "character": 0 }, "end": { "line": end, "character": 1 } });
        let area = json!({ "name": "area", "kind": 6, "range": range(1, 3), "selectionRange": range(1, 1) });
        let block = json!({ "name": "impl<T> Shape for Circle<T>", "kind": 19, "range": range(0, 4), "selectionRange": range(0, 0), "children": [area] });
        let outline: DocumentSymbolResponse = serde_json::from_value(json!([block])).unwrap();
        assert_eq!(find_symbol(outline, "Circle.area", None).unwrap().start_line, 2);
    }

    #[test]
    fn several_answers_need_a_line_which_picks_the_innermost() {
        let error = find_symbol(outline(), "Orders.Place", None).unwrap_err().to_string();
        assert!(error.contains("2 declarations"), "{error}");
        assert_eq!(find_symbol(outline(), "Orders.Place", Some(12)).unwrap().name, "Place(Order, bool)");
        assert_eq!(find_symbol(outline(), "Orders", Some(5)).unwrap().kind, SymbolKind::METHOD);
        assert!(find_symbol(outline(), "Missing", None).is_err());
    }

    #[test]
    fn a_declarations_lines_are_replaced_inserted_around_or_deleted() {
        let text = "a\nfn f() {\n}\nb";
        let span = SymbolSpan { name: "f".to_string(), kind: SymbolKind::FUNCTION, start_line: 2, end_line: 3 };
        assert_eq!(edit_lines(text, &span, SymbolEdit::Replace("fn g() {}\n".to_string())), ("a\nfn g() {}\nb".to_string(), Some((2, 2))));
        assert_eq!(edit_lines(text, &span, SymbolEdit::InsertAfter("\nfn h() {}".to_string())).0, "a\nfn f() {\n}\n\nfn h() {}\nb");
        assert_eq!(edit_lines(text, &span, SymbolEdit::InsertBefore("// f".to_string())), ("a\n// f\nfn f() {\n}\nb".to_string(), Some((2, 2))));
        assert_eq!(edit_lines(text, &span, SymbolEdit::Delete), ("a\nb".to_string(), None));
    }
}
