//! What a call acts on, found once for the call before its handler runs: the machine or
//! the remote project's machine that runs it, this machine's Lead, a project as its list
//! and its chat know it, or one of a project's workspaces. The agent of a thread its chat
//! bound to a workspace of a project's acts in that workspace, whichever one the user is
//! looking at, and names files there only, unless it names another project.

use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use code_code_chat::closing::LEAD;
use code_code_core::handle::WorkspaceHandle;
use code_code_core::events::FrontendId;
use code_code_core::ide::{ProjectRef, ResolvedWorkspace, ThreadBinding, WorkspaceRequest};
use code_code_core::plugin::Provisioning;
use code_code_core::plugin::remote::{RemoteMachine, RemoteWorkspace};
use code_code_core::runtime::Model;
use code_code_core::workspace::Workspace;
use code_code_core::{Ide, paths};
use serde_json::{Value, json};

use crate::caller::features_of;
use crate::tools::Scope;
use crate::{ToolArgs, ToolId, window};

/// Whom a call acts for: what decides what it acts on when it names nothing.
pub(super) enum Asker {
    /// A caller bound to no thread's workspace, working for the project `home` when it
    /// works for one ([`crate::caller::Origin::project`]).
    Free { home: Option<ProjectRef> },
    /// The agent of a thread its chat bound to a workspace of a project of this machine.
    /// A `confined` call acts on that workspace only: another machine's code-code asked
    /// for it on the thread's behalf.
    Thread { binding: Box<ThreadBinding>, confined: bool },
}

/// Where a call goes.
pub(super) enum Route {
    /// Nowhere in particular: the tool acts on no project.
    Global,
    /// The machine added as `machine` runs the call, with `args`.
    Machine { machine: Rc<dyn RemoteMachine>, args: Value },
    /// The machine of a remote project runs the call, with `args`, which name the project.
    Remote { workspace: Rc<dyn RemoteWorkspace>, args: Value },
    /// The call runs here, on what the target is.
    Here(Target),
}

/// What a call that runs here acts on.
pub(super) enum Target {
    /// This machine's Lead: a chat, in no project.
    Lead,
    /// A project as the list and its chat know it: the original, whichever workspace the
    /// caller's thread works in.
    Owner(ProjectRef),
    /// One of a project's workspaces.
    Workspace(Place),
}

/// A workspace a call acts in, and where its caller may name files.
pub(super) struct Place {
    resolved: ResolvedWorkspace,
    editor: Option<FrontendId>,
    /// What the caller's thread may name files in; `None` for a caller of no thread, which
    /// names any.
    files: Option<Files>,
}

/// The folder a thread's agent names files in.
struct Files {
    root: PathBuf,
    /// What the folder is, to the agent: its worktree, or the project's folder.
    noun: &'static str,
    thread: String,
}

/// What a call aims at, before its workspace is resolved.
enum Aim {
    Lead,
    /// The project at this index, in its original workspace.
    Project(usize),
    /// The project at `ix`, in the workspace the thread of `binding` works in.
    Own { ix: usize, binding: Box<ThreadBinding>, files: Files },
}

impl Asker {
    /// Whom a call from the caller whose thread's record is `record` acts for; `home` is
    /// the project of this machine it works for, if any.
    pub(super) fn of(binding: Option<ThreadBinding>, home: Option<ProjectRef>) -> Asker {
        match binding {
            Some(binding) => Asker::Thread { binding: Box::new(binding), confined: false },
            None => Asker::Free { home },
        }
    }
}

impl Route {
    /// Where a call of `tool` with `args`, for `asker`, goes: the workspace it acts in
    /// resolved, a thread's opened the first time; nothing is shown.
    pub(super) async fn of(ide: &Model<Ide>, tool: &ToolId, args: &ToolArgs, asker: Asker) -> anyhow::Result<Route> {
        let confined = matches!(asker, Asker::Thread { confined: true, .. });
        if let Some(name) = args.text("machine").filter(|_| tool.runs_on_machine()) {
            anyhow::ensure!(!confined, "This call acts in its thread's workspace: it cannot name a machine");
            let machine = ide.read().machine(name).cloned().ok_or_else(|| anyhow::anyhow!("No machine {name} is added; list_machines lists them"))?;
            return Ok(Route::Machine { machine, args: without(args, "machine") });
        }
        let scope = tool.scope();
        if scope == Scope::Global {
            return Ok(Route::Global);
        }
        let aim = aim(&ide.read(), args, &asker)?;
        anyhow::ensure!(!confined || matches!(aim, Aim::Own { .. }), "This call acts in its thread's workspace: it cannot name another project");
        let (request, files) = {
            let ide = ide.read();
            match aim {
                Aim::Lead => return Ok(Route::Here(Target::Lead)),
                Aim::Project(ix) => {
                    let project = &ide.projects()[ix];
                    if let Some(remote) = project.remote().filter(|_| scope.runs_where_its_project_does()) {
                        let args = naming(args, project.path());
                        return Ok(Route::Remote { workspace: remote.clone(), args });
                    }
                    if matches!(scope, Scope::Entry | Scope::Owner) {
                        return Ok(Route::Here(Target::Owner(project.reference())));
                    }
                    (WorkspaceRequest::Original(project.reference()), None)
                }
                Aim::Own { ix, binding, files } => {
                    let owner = ide.projects()[ix].reference();
                    if matches!(scope, Scope::Entry | Scope::Owner) {
                        return Ok(Route::Here(Target::Owner(owner)));
                    }
                    (WorkspaceRequest::Bound { owner, binding }, Some(files))
                }
            }
        };
        let resolved = Ide::resolve_workspace(ide, request).await?;
        Ok(Route::Here(Target::Workspace(Place { resolved, files, editor: None })))
    }

    /// The machine a call runs on, as this one names it; `None` for this one.
    pub(super) fn machine(&self) -> Option<String> {
        match self {
            Route::Machine { machine, .. } => Some(machine.name()),
            Route::Remote { workspace, .. } => Some(workspace.location()),
            Route::Global | Route::Here(_) => None,
        }
    }
}

impl Target {
    pub(super) fn bind_editor(&mut self, requested: Option<FrontendId>) {
        if let Target::Workspace(place) = self
            && let WorkspaceHandle::Local { workspace, .. } = &place.resolved.handle
        {
            place.editor = workspace.read().editor_target(requested);
        }
    }

    pub(super) fn editor(&self) -> Option<FrontendId> {
        match self {
            Target::Workspace(place) => place.editor,
            _ => None,
        }
    }

    pub(super) fn editors<R>(&self, workspace: &Model<Workspace>, f: impl FnOnce(&mut Workspace) -> R) -> R {
        workspace.update(|w| w.with_editors(self.editor(), f))
    }

    /// The project acted on: as the list holds it; `None` for the Lead.
    pub(super) fn owner(&self) -> Option<&ProjectRef> {
        match self {
            Target::Lead => None,
            Target::Owner(owner) => Some(owner),
            Target::Workspace(place) => Some(&place.resolved.owner),
        }
    }

    /// The index of the project acted on in the list; the Lead is in no project.
    pub(super) fn index(&self, ide: &Ide) -> anyhow::Result<usize> {
        match self.owner() {
            Some(owner) => ide.index_of(owner),
            None => Err(in_no_project()),
        }
    }

    /// The workspace acted in, in this process.
    pub(super) fn workspace(&self) -> anyhow::Result<Model<Workspace>> {
        match &self.handle()? {
            WorkspaceHandle::Local { workspace, .. } => Ok(workspace.clone()),
            WorkspaceHandle::Remote(remote) => anyhow::bail!("This workspace runs on {}", remote.location()),
        }
    }

    /// The workspace acted in, as frontends hold it: a remote project's is its copy here.
    pub(super) fn handle(&self) -> anyhow::Result<&WorkspaceHandle> {
        match self {
            Target::Lead => Err(in_no_project()),
            Target::Owner(owner) => anyhow::bail!("{} is acted on as a project here, not in one of its workspaces", owner.path.display()),
            Target::Workspace(place) => Ok(&place.resolved.handle),
        }
    }

    /// The file `path` names, which must be absolute, and the workspace acted in.
    pub(super) fn file(&self, args: &ToolArgs) -> anyhow::Result<(PathBuf, Model<Workspace>)> {
        let path = self.path(args, "path")?;
        anyhow::ensure!(path.is_absolute(), "`path` must be absolute: {}", path.display());
        Ok((path, self.workspace()?))
    }

    /// The file or folder the argument `key` names, when the call gives it, checked as
    /// [`Self::path`] checks it.
    pub(super) fn optional_path(&self, args: &ToolArgs, key: &str) -> anyhow::Result<Option<PathBuf>> {
        match args.text(key) {
            Some(_) => self.path(args, key).map(Some),
            None => Ok(None),
        }
    }

    /// The file or folder the argument `key` names. A thread's agent acting in its own
    /// workspace names one there, by an absolute path, which the file system resolves
    /// there too.
    pub(super) fn path(&self, args: &ToolArgs, key: &str) -> anyhow::Result<PathBuf> {
        let path = args.required_path(key)?;
        if self.files().is_some() {
            anyhow::ensure!(path.is_absolute(), "`{key}` must be absolute: {}", path.display());
            self.ensure_names(Path::new(args.required_text(key)?))?;
        }
        Ok(path)
    }

    /// Fail when a thread's agent acting in its own workspace would change `path`, which
    /// is not there.
    pub(super) fn ensure_names(&self, path: &Path) -> anyhow::Result<()> {
        match self.files() {
            Some(files) => files.ensure_holds(path),
            None => Ok(()),
        }
    }

    /// Show the project acted on, in the workspace acted in; the Lead is in no project,
    /// so nothing changes for it.
    pub(super) fn show(&self, ide: &mut Ide) -> anyhow::Result<()> {
        match self {
            Target::Lead => Ok(()),
            Target::Owner(owner) => ide.show_original(ide.index_of(owner)?),
            Target::Workspace(place) => ide.present(&place.resolved),
        }
    }

    /// Show the project acted on, in the workspace acted in, in the window attached that was
    /// used last, whose editors the call acts on from now on. Without one nothing changes.
    pub(super) async fn show_in_window(&mut self, ide: &Model<Ide>) -> anyhow::Result<()> {
        let Target::Workspace(place) = self else {
            return Ok(());
        };
        let shown = window::show(ide, place.resolved.owner.clone(), place.resolved.thread.clone()).await?;
        if shown.is_some() {
            self.bind_editor(shown);
        }
        Ok(())
    }

    /// What an answer gives as its `project`: the project's path, or [`LEAD`].
    pub(super) fn label(&self) -> Value {
        match self.owner() {
            Some(owner) => json!(owner.path),
            None => json!(LEAD),
        }
    }

    /// Fail when the project acted on lacks what `tool` needs ([`crate::Tool::needs`]): a
    /// tool listed for some kind of project is refused for another.
    pub(super) fn ensure_takes(&self, ide: &Model<Ide>, tool: &ToolId) -> anyhow::Result<()> {
        let Some(feature) = tool.needs() else {
            return Ok(());
        };
        let workspace = match self {
            Target::Lead => return Ok(()),
            Target::Owner(owner) => ide.update(|ide| ide.loaded_workspace(ide.index_of(owner)?))?,
            Target::Workspace(place) => match &place.resolved.handle {
                WorkspaceHandle::Local { workspace, .. } => workspace.clone(),
                WorkspaceHandle::Remote(_) => return Ok(()),
            },
        };
        if features_of(&workspace.read()).contains(&feature) {
            return Ok(());
        }
        let ide = ide.read();
        let name = ide.projects()[self.index(&ide)?].name();
        anyhow::bail!("{name} has no {}, which {} needs", feature.noun(), tool.name())
    }

    fn files(&self) -> Option<&Files> {
        match self {
            Target::Workspace(place) => place.files.as_ref(),
            Target::Lead | Target::Owner(_) => None,
        }
    }
}

impl Files {
    /// The folder the thread of `binding`, working for the project at `ix`, names files in.
    fn of(ide: &Ide, ix: usize, binding: &ThreadBinding) -> Files {
        let thread = binding.thread.clone();
        match (&binding.checkout, binding.provisioning) {
            (Some(checkout), Provisioning::MappedCheckout) => Files { root: checkout.worktree.clone(), noun: "worktree", thread },
            _ => Files { root: ide.projects()[ix].dir().to_path_buf(), noun: "project folder", thread },
        }
    }

    /// Whether `path`, as spelled, is in the folder.
    fn holds(&self, path: &Path) -> bool {
        paths::relative_to(path, &self.root).is_some()
    }

    /// Fail unless `raw` is in the folder as spelled and as the file system resolves it:
    /// its nearest existing ancestor followed through links, the rest of it climbing out
    /// of none.
    fn ensure_holds(&self, raw: &Path) -> anyhow::Result<()> {
        anyhow::ensure!(self.holds(&paths::normalize(raw)), self.outside(raw));
        let existing = raw.ancestors().find(|ancestor| std::fs::symlink_metadata(ancestor).is_ok()).ok_or_else(|| self.outside(raw))?;
        let real = paths::canonical(existing).ok_or_else(|| self.outside(raw))?;
        let rest = raw.strip_prefix(existing).map_err(|_| self.outside(raw))?;
        anyhow::ensure!(rest.components().all(|component| matches!(component, Component::Normal(_))), self.outside(raw));
        let root = paths::canonical(&self.root).unwrap_or_else(|| self.root.clone());
        anyhow::ensure!(paths::relative_to(&real.join(rest), &root).is_some(), self.outside(raw));
        Ok(())
    }

    fn outside(&self, path: &Path) -> anyhow::Error {
        anyhow::anyhow!(
            "{} is not in the {} thread {} works in ({}): name a file there, or the project it is in",
            path.display(),
            self.noun,
            self.thread,
            self.root.display()
        )
    }
}

/// Why the Lead is no target of a tool that acts on a project.
fn in_no_project() -> anyhow::Error {
    anyhow::anyhow!("The Lead is a chat, in no project: use the chat tools (send_chat_message, get_chat_thread...) with project \"{LEAD}\"")
}

/// What a call with `args` for `asker` aims at.
fn aim(ide: &Ide, args: &ToolArgs, asker: &Asker) -> anyhow::Result<Aim> {
    match asker {
        Asker::Free { home } => free_aim(ide, args, home.as_ref()),
        Asker::Thread { binding, .. } => thread_aim(ide, args, binding),
    }
}

/// What a call of a caller of no thread aims at: the project `project` names; else, for
/// a call with a `path`, the project holding it on the only machine with one (see
/// [`Ide::project_holding_on_any_machine`]); else the caller's `home`; else the active one.
fn free_aim(ide: &Ide, args: &ToolArgs, home: Option<&ProjectRef>) -> anyhow::Result<Aim> {
    let path = args.text("path");
    match args.text("project") {
        Some(LEAD) => Ok(Aim::Lead),
        Some(query) => Ok(Aim::Project(ide.find_project(query)?)),
        None => {
            if let Some(holding) = path.map(|path| ide.project_holding_on_any_machine(path)).transpose()?.flatten() {
                return Ok(Aim::Project(holding));
            }
            match home.filter(|_| path.is_none()).and_then(|home| ide.index_of(home).ok()) {
                Some(home) => Ok(Aim::Project(home)),
                None => Ok(Aim::Project(ide.active().ok_or_else(|| anyhow::anyhow!("No project is open in code-code"))?)),
            }
        }
    }
}

/// What a call of the agent of the thread of `binding` aims at: its own workspace, unless
/// the call names another project, or a `path` another project holds; a path in its
/// project's folder or another thread's worktree, out of its own, is refused. Its project
/// is to be open.
fn thread_aim(ide: &Ide, args: &ToolArgs, binding: &ThreadBinding) -> anyhow::Result<Aim> {
    let owner = ProjectRef { path: binding.project.clone(), machine: None };
    let ix = ide.index_of(&owner).map_err(|_| {
        anyhow::anyhow!("Thread {} works for {}, which is not open in code-code: open it, or name the project to act on", binding.thread, binding.project.display())
    })?;
    let files = Files::of(ide, ix, binding);
    let path = args.path("path");
    match args.text("project") {
        Some(LEAD) => Ok(Aim::Lead),
        Some(query) => match ide.find_project(query) {
            Ok(named) if named == ix => Ok(Aim::Own { ix, binding: Box::new(binding.clone()), files }),
            Ok(named) => Ok(Aim::Project(named)),
            Err(_) if files.holds(&paths::normalize(Path::new(query))) => Ok(Aim::Own { ix, binding: Box::new(binding.clone()), files }),
            Err(error) => Err(error),
        },
        None => match path {
            Some(path) if !files.holds(&path) => {
                if let Some(other) = ide.thread_in_checkout(ix, &path) {
                    anyhow::bail!("{} is in thread {other}'s worktree: {}", path.display(), files.outside(&path));
                }
                anyhow::ensure!(paths::relative_to(&path, ide.projects()[ix].dir()).is_none(), files.outside(&path));
                match ide.project_holding_on_any_machine(&path.to_string_lossy())? {
                    Some(holding) => Ok(Aim::Project(holding)),
                    None => {
                        anyhow::ensure!(binding.provisioning != Provisioning::MappedCheckout, files.outside(&path));
                        Ok(Aim::Own { ix, binding: Box::new(binding.clone()), files })
                    }
                }
            }
            _ => Ok(Aim::Own { ix, binding: Box::new(binding.clone()), files }),
        },
    }
}

/// `args` without the argument `key`.
fn without(args: &ToolArgs, key: &str) -> Value {
    let mut args = args.all().as_object().cloned().unwrap_or_default();
    args.remove(key);
    Value::Object(args)
}

/// `args` with `project` naming the project at `path`.
fn naming(args: &ToolArgs, path: &Path) -> Value {
    let mut args = args.all().as_object().cloned().unwrap_or_default();
    args.insert("project".into(), path.to_string_lossy().into());
    Value::Object(args)
}
