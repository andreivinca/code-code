//! What a call acts on: the project it names, the one that holds its `path`, or this
//! machine's Lead.

use std::path::PathBuf;

use code_code_core::runtime::Model;
use code_code_core::workspace::Workspace;
use code_code_core::Ide;
use serde_json::{Value, json};

use crate::ToolArgs;

/// What `project` is for this machine's Lead: the left panel's chat, in no project.
pub(super) const LEAD: &str = "@lead";

/// What a call acts on: this machine's Lead, or the project at an index of the list.
#[derive(Clone, Copy)]
pub(super) enum Target {
    Lead,
    Project(usize),
}

impl Target {
    /// What `project` names: the Lead for [`LEAD`], else a project (the active one when
    /// the call names none).
    pub(super) fn named(ide: &Ide, args: &ToolArgs) -> anyhow::Result<Target> {
        match args.text("project") {
            Some(LEAD) => Ok(Target::Lead),
            project => Ok(Target::Project(ide.project_index(project)?)),
        }
    }

    /// Its workspace, loaded if needed.
    pub(super) fn workspace(self, ide: &mut Ide) -> anyhow::Result<Model<Workspace>> {
        match self {
            Target::Lead => anyhow::bail!("The Lead is a chat, in no project: use the chat tools (send_chat_message, get_chat_thread...) with project \"@lead\""),
            Target::Project(index) => ide.loaded_workspace(index),
        }
    }

    /// Show its project; the Lead is in no project, so nothing changes for it.
    pub(super) fn show(self, ide: &mut Ide) -> anyhow::Result<()> {
        match self {
            Target::Lead => Ok(()),
            Target::Project(index) => ide.activate(index),
        }
    }

    /// What an answer gives as its `project`: the project's path, or [`LEAD`].
    pub(super) fn label(self, ide: &Ide) -> Value {
        match self {
            Target::Lead => json!(LEAD),
            Target::Project(index) => json!(ide.projects()[index].path()),
        }
    }
}

/// The project a call acts on: the one `project` names; else, for a call with a
/// `path`, the project holding it on the only machine with one (see
/// [`Ide::project_holding_on_any_machine`]); else the active one. `None` for [`LEAD`],
/// and when there is no such project.
pub(super) fn project_of_call(ide: &Ide, args: &ToolArgs) -> anyhow::Result<Option<usize>> {
    if let (None, Some(path)) = (args.text("project"), args.text("path"))
        && let Some(holding) = ide.project_holding_on_any_machine(path)?
    {
        return Ok(Some(holding));
    }
    match Target::named(ide, args) {
        Ok(Target::Project(index)) => Ok(Some(index)),
        Ok(Target::Lead) | Err(_) => Ok(None),
    }
}

/// The workspace of the project a call names (the active one when it names none), loaded
/// if needed; [`LEAD`] has none.
pub(super) fn resolve(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Model<Workspace>> {
    ide.update(|ide| Target::named(ide, args)?.workspace(ide))
}

/// The `path` a file tool acts on, and the project it acts in: the one named, else
/// the one whose folder holds the path.
pub(super) fn path_and_workspace(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<(PathBuf, Model<Workspace>)> {
    let path = args.required_path("path")?;
    anyhow::ensure!(path.is_absolute(), "`path` must be absolute: {}", path.display());
    let workspace = ide.update(|ide| {
        let ix = ide.project_for_path(&path, args.text("project"))?;
        ide.loaded_workspace(ix)
    })?;
    Ok((path, workspace))
}

/// Show the project at `ix`; its workspace, loaded if needed, and its name.
pub(super) fn shown_project(ide: &mut Ide, ix: usize) -> anyhow::Result<(Model<Workspace>, String)> {
    ide.activate(ix)?;
    Ok((ide.loaded_workspace(ix)?, ide.projects()[ix].name().to_string()))
}
