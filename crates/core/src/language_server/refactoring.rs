//! What the language server changes in the code when asked: a symbol renamed
//! wherever it is used, and the code actions it offers (quick fixes, refactorings).

use std::future::Future;
use std::path::Path;

use lsp_types::{CodeAction, CodeActionOrCommand, Diagnostic, Position, Range, WorkspaceEdit};
use serde_json::{Value, json};

use super::positions::uri_from_path;
use super::server::LanguageServer;

impl LanguageServer {
    /// The changes that rename the symbol at `position` of `path` to `new_name`;
    /// `None` when there is nothing there to rename.
    pub fn rename(&self, path: &Path, position: Position, new_name: &str) -> impl Future<Output = anyhow::Result<Option<WorkspaceEdit>>> + use<> {
        let request = uri_from_path(path).map(|uri| {
            let params = json!({ "textDocument": { "uri": uri.as_str() }, "position": position, "newName": new_name });
            self.client.request("textDocument/rename", params)
        });
        async move { Ok(serde_json::from_value::<Option<WorkspaceEdit>>(request?.await?)?) }
    }

    /// The code actions the server offers for `range` of `path`, where it found the
    /// problems `diagnostics`. Bare commands, which change nothing by themselves, and
    /// the actions the server says cannot be taken there are left out.
    pub fn code_actions(&self, path: &Path, range: Range, diagnostics: Vec<Diagnostic>) -> impl Future<Output = anyhow::Result<Vec<CodeAction>>> + use<> {
        let request = uri_from_path(path).map(|uri| {
            let params = json!({ "textDocument": { "uri": uri.as_str() }, "range": range, "context": { "diagnostics": diagnostics } });
            self.client.request("textDocument/codeAction", params)
        });
        async move { Ok(code_actions(request?.await?)) }
    }

    /// `action` with its changes, which some servers work out only when asked.
    pub fn resolve_code_action(&self, action: CodeAction) -> impl Future<Output = anyhow::Result<CodeAction>> + use<> {
        let request = match action.edit.is_none() && action.data.is_some() && self.resolves_code_actions.get() {
            true => Some(self.client.request("codeAction/resolve", json!(action))),
            false => None,
        };
        async move {
            match request {
                Some(request) => Ok(serde_json::from_value(request.await?)?),
                None => Ok(action),
            }
        }
    }
}

/// The code actions of a code action answer that can be taken; its bare commands are left out.
fn code_actions(result: Value) -> Vec<CodeAction> {
    let answer = serde_json::from_value::<Option<Vec<CodeActionOrCommand>>>(result).ok().flatten().unwrap_or_default();
    answer
        .into_iter()
        .filter_map(|item| match item {
            CodeActionOrCommand::CodeAction(action) => action.disabled.is_none().then_some(action),
            CodeActionOrCommand::Command(_) => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::code_actions;

    #[test]
    fn code_actions_are_kept_and_bare_commands_left_out() {
        let answer = json!([
            { "title": "Add using System.Text;", "kind": "quickfix", "data": { "id": 1 } },
            { "title": "Show references", "command": "editor.action.showReferences" },
            { "title": "Extract method", "kind": "refactor.extract", "disabled": { "reason": "Select statements" } },
        ]);
        let actions = code_actions(answer);
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].title, "Add using System.Text;");
        assert!(code_actions(json!(null)).is_empty());
    }
}
