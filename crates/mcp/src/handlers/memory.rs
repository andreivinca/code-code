//! The memory a project's agents share ([`code_code_core::project_memory`]), kept on the
//! machine the project is on: every thread of the project has the same, whichever workspace
//! it works in.

use code_code_core::project_memory::ProjectMemory;
use serde_json::{Value, json};

use super::target::Target;
use crate::ToolArgs;

pub(super) fn get_project_memory(target: &Target) -> anyhow::Result<Value> {
    let memory = memory_of(target)?;
    Ok(json!({ "path": memory.file(), "notes": memory.notes()? }))
}

pub(super) fn save_project_memory(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let memory = memory_of(target)?;
    let title = args.required_text("title")?;
    let created = memory.save(title, args.required_text("text")?)?;
    Ok(json!({ "path": memory.file(), "title": title, "created": created }))
}

pub(super) fn delete_project_memory(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let memory = memory_of(target)?;
    let title = args.required_text("title")?;
    memory.delete(title)?;
    Ok(json!({ "path": memory.file(), "deleted": title }))
}

/// Show the file in a tab of the workspace the call acts in.
pub(super) fn open_project_memory(target: &Target) -> anyhow::Result<Value> {
    let path = memory_of(target)?.ensure()?;
    target.workspace()?.update(|w| w.open_at_for(target.editor(), &path, 1, 1));
    Ok(json!({ "opened": path }))
}

/// The memory of the project acted on; the Lead, in no project, has none.
fn memory_of(target: &Target) -> anyhow::Result<ProjectMemory> {
    let owner = target.owner().ok_or_else(|| anyhow::anyhow!("The Lead is in no project: name the project whose memory it is"))?;
    ProjectMemory::of(&owner.path)
}
