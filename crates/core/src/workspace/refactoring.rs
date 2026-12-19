//! Changes to the code that the language server works out, for agents: a symbol
//! renamed wherever it is used, and a code action applied (a quick fix, a
//! refactoring). Each file changes through the editor, as typing the change would.

use std::future::Future;
use std::path::{Path, PathBuf};

use lsp_types::{CodeAction, Diagnostic, DocumentChangeOperation, DocumentChanges, OneOf, Range, TextEdit, WorkspaceEdit};

use super::Workspace;
use super::code_intelligence::ServerState;
use super::live_diagnostics::open_spelling;
use crate::events::FrontendId;
use crate::language_server::{byte_offset, path_from_uri};
use crate::paths::same_path;

/// A file a change of the language server's changed, and in how many places.
pub struct EditedFile {
    pub path: PathBuf,
    pub edits: usize,
}

impl Workspace {
    /// For agents: the changes that rename the symbol at `line` and `column` (one-based,
    /// the column in characters) of `path` to `new_name`; `None` when there is nothing
    /// there to rename.
    pub fn rename_at(&self, path: &Path, line: usize, column: usize, new_name: &str) -> anyhow::Result<impl Future<Output = anyhow::Result<Option<WorkspaceEdit>>> + use<>> {
        let position = self.protocol_position(path, line, column)?;
        Ok(self.running_server()?.rename(path, position, new_name))
    }

    /// For agents: the code actions the server offers from `start` to `end` of `path`
    /// (one-based lines and columns in characters), told the problems it found there.
    pub fn code_actions_at(&self, path: &Path, start: (usize, usize), end: (usize, usize)) -> anyhow::Result<impl Future<Output = anyhow::Result<Vec<CodeAction>>> + use<>> {
        let range = Range::new(self.protocol_position(path, start.0, start.1)?, self.protocol_position(path, end.0, end.1)?);
        let diagnostics = self.diagnostics_within(path, range);
        Ok(self.running_server()?.code_actions(path, range, diagnostics))
    }

    /// For agents: `action` with its changes, which some servers work out only when asked.
    pub fn resolve_code_action(&self, action: CodeAction) -> anyhow::Result<impl Future<Output = anyhow::Result<CodeAction>> + use<>> {
        Ok(self.running_server()?.resolve_code_action(action))
    }

    /// For agents, before asking the server about `path`: hand it the file's text as
    /// the editor has it now, so that the places it answers are of that text.
    pub fn hand_current_text(&self, path: &Path) -> anyhow::Result<()> {
        let server = self.running_server()?;
        let (text, _) = self.file_text(path)?;
        let path = open_spelling(&server, path).unwrap_or_else(|| path.to_path_buf());
        server.set_text(&path, &text);
        Ok(())
    }

    /// The problems the server told of in `path` that touch `range`.
    fn diagnostics_within(&self, path: &Path, range: Range) -> Vec<Diagnostic> {
        let ServerState::Running { diagnostics, .. } = &self.code_intelligence else {
            return Vec::new();
        };
        diagnostics
            .files()
            .filter(|file| same_path(&file.path, path))
            .flat_map(|file| file.diagnostics.iter())
            .filter(|diagnostic| diagnostic.range.start <= range.end && range.start <= diagnostic.range.end)
            .cloned()
            .collect()
    }

    /// Make the changes `edit` holds, as the editor of frontend `editor` typing them,
    /// and save each file changed when `save` is set. Every file's new text is worked
    /// out before the first one changes, so a change that does not fit changes nothing.
    /// Neither does a change to a file `allowed` refuses.
    pub fn apply_workspace_edit(&mut self, edit: WorkspaceEdit, allowed: impl Fn(&Path) -> anyhow::Result<()>, save: bool, editor: FrontendId) -> anyhow::Result<Vec<EditedFile>> {
        let mut changed = Vec::new();
        for (path, edits) in text_edits_by_file(edit)? {
            allowed(&path)?;
            let (text, _) = self.file_text(&path)?;
            changed.push((EditedFile { path, edits: edits.len() }, apply_text_edits(&text, edits)?));
        }
        let mut edited = Vec::with_capacity(changed.len());
        for (file, text) in changed {
            self.write_file(&file.path, text, save, editor)?;
            edited.push(file);
        }
        Ok(edited)
    }
}

/// The text edits of `edit`, file by file, in the order it gives them. Files created,
/// renamed or deleted are refused: the IDE does not tell servers it takes them.
fn text_edits_by_file(edit: WorkspaceEdit) -> anyhow::Result<Vec<(PathBuf, Vec<TextEdit>)>> {
    let mut by_file: Vec<(PathBuf, Vec<TextEdit>)> = Vec::new();
    let mut add = |uri: &lsp_types::Uri, edits: Vec<TextEdit>| -> anyhow::Result<()> {
        let path = path_from_uri(uri).ok_or_else(|| anyhow::anyhow!("The change is to {}, which is not a file", uri.as_str()))?;
        match by_file.iter_mut().find(|(known, _)| same_path(known, &path)) {
            Some((_, known)) => known.extend(edits),
            None => by_file.push((path, edits)),
        }
        Ok(())
    };
    match edit.document_changes {
        Some(DocumentChanges::Edits(documents)) => {
            for document in documents {
                add(&document.text_document.uri, document.edits.into_iter().map(plain_edit).collect())?;
            }
        }
        Some(DocumentChanges::Operations(operations)) => {
            for operation in operations {
                match operation {
                    DocumentChangeOperation::Edit(document) => add(&document.text_document.uri, document.edits.into_iter().map(plain_edit).collect())?,
                    DocumentChangeOperation::Op(_) => anyhow::bail!("The change creates, renames or deletes files, which code-code does not do for a language server"),
                }
            }
        }
        None => {
            for (uri, edits) in edit.changes.into_iter().flatten() {
                add(&uri, edits)?;
            }
        }
    }
    Ok(by_file)
}

fn plain_edit(edit: OneOf<TextEdit, lsp_types::AnnotatedTextEdit>) -> TextEdit {
    match edit {
        OneOf::Left(edit) => edit,
        OneOf::Right(annotated) => annotated.text_edit,
    }
}

/// `text` with `edits` made, their ranges being of `text` as it is. Edits at the same
/// place go in in their order; edits that overlap are refused.
fn apply_text_edits(text: &str, edits: Vec<TextEdit>) -> anyhow::Result<String> {
    let mut spans: Vec<(usize, usize, String)> =
        edits.into_iter().map(|edit| (byte_offset(text, edit.range.start), byte_offset(text, edit.range.end), edit.new_text)).collect();
    spans.sort_by_key(|(start, end, _)| (*start, *end));
    for pair in spans.windows(2) {
        anyhow::ensure!(pair[0].1 <= pair[1].0, "The language server's changes overlap; nothing was changed");
    }
    let mut edited = text.to_string();
    for (start, end, new_text) in spans.into_iter().rev() {
        anyhow::ensure!(start <= end, "The language server gave a change that ends before it starts; nothing was changed");
        edited.replace_range(start..end, &new_text);
    }
    Ok(edited)
}

#[cfg(test)]
mod tests {
    use lsp_types::{Position, Range, TextEdit, WorkspaceEdit};
    use serde_json::json;

    use super::{apply_text_edits, text_edits_by_file};
    use crate::language_server::uri_from_path;

    fn edit(from: (u32, u32), to: (u32, u32), text: &str) -> TextEdit {
        TextEdit::new(Range::new(Position::new(from.0, from.1), Position::new(to.0, to.1)), text.to_string())
    }

    #[test]
    fn edits_apply_from_the_end_so_their_ranges_hold() {
        let text = "let count = 1;\nprint(count);\n";
        let edits = vec![edit((0, 4), (0, 9), "total"), edit((1, 6), (1, 11), "total")];
        assert_eq!(apply_text_edits(text, edits).unwrap(), "let total = 1;\nprint(total);\n");
    }

    #[test]
    fn inserts_at_one_place_keep_their_order_and_overlaps_are_refused() {
        let inserts = vec![edit((0, 0), (0, 0), "a"), edit((0, 0), (0, 0), "b")];
        assert_eq!(apply_text_edits("x", inserts).unwrap(), "abx");
        let overlapping = vec![edit((0, 0), (0, 3), "a"), edit((0, 2), (0, 4), "b")];
        assert!(apply_text_edits("xxxxx", overlapping).is_err());
    }

    #[test]
    fn changes_and_document_changes_read_as_edits_by_file() {
        let uri = uri_from_path(&std::env::temp_dir().join("a.rs")).unwrap();
        let (file, created) = (uri.as_str(), uri_from_path(&std::env::temp_dir().join("new.rs")).unwrap());
        let range = json!({ "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } });
        let changes: WorkspaceEdit = serde_json::from_value(json!({ "changes": { file: [{ "range": range, "newText": "b" }] } })).unwrap();
        assert_eq!(text_edits_by_file(changes).unwrap()[0].1.len(), 1);
        let document = json!({ "textDocument": { "uri": file, "version": 3 }, "edits": [{ "range": range, "newText": "b" }] });
        let documents: WorkspaceEdit = serde_json::from_value(json!({ "documentChanges": [document.clone(), document] })).unwrap();
        let by_file = text_edits_by_file(documents).unwrap();
        assert_eq!((by_file.len(), by_file[0].1.len()), (1, 2));
        let create: WorkspaceEdit = serde_json::from_value(json!({ "documentChanges": [{ "kind": "create", "uri": created.as_str() }] })).unwrap();
        assert!(text_edits_by_file(create).is_err());
    }
}
