//! The user's suggestions for agents, a file of the code-code app rather than of a project,
//! and what the handshake tells the caller with them.

use code_code_core::agent_instructions::{self, Suggestions};
use code_code_core::handle::WorkspaceHandle;
use code_code_core::runtime::Model;
use code_code_core::workspace::Command;
use code_code_core::Ide;
use serde_json::{Value, json};

use crate::caller::Calling;
use crate::protocol;

/// The user's suggestions (`text`; empty when there are none, or when the file still
/// holds the suggestions code-code no longer gives, which `retired` says), and what the
/// handshake tells the caller who `calling` is (`instructions`).
pub(super) fn get_agent_instructions(calling: &Calling) -> anyhow::Result<Value> {
    let retired = agent_instructions::suggestions() == Suggestions::Retired;
    Ok(json!({
        "path": agent_instructions::path(),
        "text": agent_instructions::read(),
        "retired": retired,
        "instructions": protocol::instructions(calling),
    }))
}

/// Show the file in a tab of the workspace shown: the active project's, else the start page's;
/// for the editors used last there.
pub(super) fn open_agent_instructions(ide: &Model<Ide>) -> anyhow::Result<Value> {
    let path = agent_instructions::ensure()?;
    let shown = ide.update(|ide| ide.current().unwrap_or_else(|| WorkspaceHandle::Local { workspace: ide.start_workspace(), frontend: ide.frontend() }));
    let shown = match shown {
        WorkspaceHandle::Local { workspace, frontend } => {
            let frontend = workspace.read().editor_target(None).unwrap_or(frontend);
            WorkspaceHandle::Local { workspace, frontend }
        }
        remote => remote,
    };
    drop(shown.send(Command::OpenFile { path: path.clone(), focus: false }));
    Ok(json!({ "opened": path }))
}
