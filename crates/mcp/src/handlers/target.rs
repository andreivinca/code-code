//! What a call acts on: the project it names, the one that holds its `path`, or this
//! machine's Lead; and of a project, the workspace the caller's thread works in when its
//! chat bound it to one of the project's, else the original's.

use std::path::{Path, PathBuf};

use code_code_core::ide::ThreadBinding;
use code_code_core::plugin::Provisioning;
use code_code_core::runtime::Model;
use code_code_core::workspace::Workspace;
use code_code_core::{Ide, paths};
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

    /// Its workspace for a call with `args` ([`project_workspace`]), loaded if needed.
    pub(super) fn workspace(self, ide: &mut Ide, args: &ToolArgs) -> anyhow::Result<Model<Workspace>> {
        match self {
            Target::Lead => anyhow::bail!("The Lead is a chat, in no project: use the chat tools (send_chat_message, get_chat_thread...) with project \"@lead\""),
            Target::Project(index) => project_workspace(ide, index, args),
        }
    }

    /// Show its project, in the workspace a call with `args` acts on; the Lead is in no
    /// project, so nothing changes for it.
    pub(super) fn show(self, ide: &mut Ide, args: &ToolArgs) -> anyhow::Result<()> {
        match self {
            Target::Lead => Ok(()),
            Target::Project(index) => show_project(ide, index, args),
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
    ide.update(|ide| Target::named(ide, args)?.workspace(ide, args))
}

/// The `path` a file tool acts on, and the project it acts in: the one named, else
/// the one whose folder holds the path. A thread working in a checkout of its own acts
/// on files of that checkout only.
pub(super) fn path_and_workspace(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<(PathBuf, Model<Workspace>)> {
    let path = args.required_path("path")?;
    anyhow::ensure!(path.is_absolute(), "`path` must be absolute: {}", path.display());
    let workspace = ide.update(|ide| {
        let ix = ide.project_for_path(&path, args.text("project"))?;
        if let Some(binding) = binding_for(ide, ix, args).filter(|binding| binding.provisioning == Provisioning::MappedCheckout) {
            ensure_in_checkout(binding, &path)?;
        }
        project_workspace(ide, ix, args)
    })?;
    Ok((path, workspace))
}

/// Show the project at `ix` in the workspace a call with `args` acts on; that workspace,
/// loaded if needed, and the project's name.
pub(super) fn shown_project(ide: &mut Ide, ix: usize, args: &ToolArgs) -> anyhow::Result<(Model<Workspace>, String)> {
    show_project(ide, ix, args)?;
    Ok((project_workspace(ide, ix, args)?, ide.projects()[ix].name().to_string()))
}

/// The workspace a call with `args` acts on of the project at `ix`, loaded if needed: the
/// one the caller's thread works in when the project is the one its chat bound it to,
/// else the original's.
pub(super) fn project_workspace(ide: &mut Ide, ix: usize, args: &ToolArgs) -> anyhow::Result<Model<Workspace>> {
    match binding_for(ide, ix, args).cloned() {
        Some(binding) => ide.thread_workspace(ix, &binding),
        None => ide.loaded_workspace(ix),
    }
}

/// Show the project at `ix` in the workspace a call with `args` acts on.
fn show_project(ide: &mut Ide, ix: usize, args: &ToolArgs) -> anyhow::Result<()> {
    match binding_for(ide, ix, args).cloned() {
        Some(binding) => ide.select_thread(ix, &binding),
        None => ide.activate(ix),
    }
}

/// The binding of the caller's thread, when its chat bound it to a workspace of the
/// project of this machine at `ix`.
fn binding_for<'a>(ide: &Ide, ix: usize, args: &'a ToolArgs) -> Option<&'a ThreadBinding> {
    let project = &ide.projects()[ix];
    args.thread().filter(|binding| !project.is_remote() && paths::same_path(&binding.project, project.path()))
}

/// Fail unless `path` is in the checkout the thread of `binding` works in.
fn ensure_in_checkout(binding: &ThreadBinding, path: &Path) -> anyhow::Result<()> {
    let checkout = binding.checkout.as_ref().map(|checkout| checkout.worktree.as_path()).unwrap_or(&binding.cwd);
    anyhow::ensure!(
        paths::relative_to(path, checkout).is_some(),
        "{} is not in the worktree thread {} works in ({}): name the file there, or the project it is in",
        path.display(),
        binding.thread,
        checkout.display()
    );
    Ok(())
}
