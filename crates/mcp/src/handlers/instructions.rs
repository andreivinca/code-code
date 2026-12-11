//! The user's suggestions for agents, a file of the code-code app rather than of a project.

use code_code_core::agent_instructions;
use code_code_core::handle::WorkspaceHandle;
use code_code_core::runtime::Model;
use code_code_core::workspace::Command;
use code_code_core::Ide;
use serde_json::{Value, json};

pub(super) fn get_agent_instructions() -> anyhow::Result<Value> {
    Ok(json!({ "path": agent_instructions::path(), "text": agent_instructions::read() }))
}

/// Show the file in a tab of the workspace shown: the active project's, else the start page's.
pub(super) fn open_agent_instructions(ide: &Model<Ide>) -> anyhow::Result<Value> {
    let path = agent_instructions::ensure()?;
    let shown = ide.update(|ide| ide.current().unwrap_or_else(|| WorkspaceHandle::Local { workspace: ide.start_workspace(), frontend: ide.frontend() }));
    drop(shown.send(Command::OpenFile { path: path.clone(), focus: false }));
    Ok(json!({ "opened": path }))
}
