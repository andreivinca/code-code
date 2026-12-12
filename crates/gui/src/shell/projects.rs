//! The projects, as the window opens, shows and closes them. Closing one asks first.

use std::path::{Path, PathBuf};

use code_code_core::handle::WorkspaceHandle;
use code_code_core::plugin::remote::Opening;
use gpui_kit::*;

use super::{Shell, close_guard};
use crate::ui::prompts;
use crate::workspace::WorkspaceView;

impl Shell {
    /// What the menu entries that open a project file (`Open Solution...`) of `machine`
    /// open (`None` for this one): its plugins', which know its projects.
    pub(crate) fn project_file_openings(&self, machine: Option<&str>) -> Vec<Opening> {
        let ide = self.ide.read();
        match machine {
            Some(machine) => ide.machine(machine).map(|machine| machine.project_file_openings()).unwrap_or_default(),
            None => ide.plugins().project_file_openings(),
        }
    }

    /// The project `view` shows; `None` for the start page.
    pub(super) fn project_of(&self, view: &Entity<WorkspaceView>, cx: &App) -> Option<usize> {
        let ide = self.ide.read();
        let workspace = view.read(cx).model();
        ide.projects().iter().position(|p| p.handle(ide.frontend()).as_ref() == Some(workspace))
    }

    /// Open the project at `path` of the machine remote project `ix` runs on.
    pub(super) fn open_beside(&mut self, ix: usize, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let (plugin, opened) = {
            let ide = self.ide.read();
            let project = &ide.projects()[ix];
            let (Some(plugin), Some(remote)) = (project.remote_plugin(), project.remote()) else {
                return;
            };
            (plugin.to_string(), remote.open_project(path.clone()))
        };
        cx.spawn_in(window, async move |this, cx| {
            let opened = opened.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Err(error) = opened.and_then(|project| this.ide.update(|ide| ide.add_remote_projects(&plugin, vec![project]))) {
                    this.report_open_error(&path, &error, cx);
                }
                this.sync(window, cx);
            });
        })
        .detach();
    }

    /// Show the project at `ix`, loading it the first time.
    pub fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.ide.update(|ide| ide.activate(ix)) {
            let path = self.ide.read().projects().get(ix).map(|p| p.path().to_path_buf());
            if let Some(path) = path {
                self.report_open_error(&path, &error, cx);
            }
        }
        self.sync(window, cx);
    }

    /// Switch to `path` if it is already a project, otherwise add it.
    pub fn open_project(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.ide.update(|ide| ide.open_project(path.clone())) {
            self.report_open_error(&path, &error, cx);
        }
        self.sync(window, cx);
    }

    /// Tell the user a project did not open.
    pub(super) fn report_open_error(&self, path: &Path, error: &anyhow::Error, cx: &mut App) {
        self.show_error(&format!("Could not open {}", path.display()), &format!("{error:#}"), cx);
    }

    /// Close a project, asking first: whether to save its unsaved changes, or else
    /// whether to close it at all.
    pub fn close_project_at(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (dirty, name, path) = {
            let ide = self.ide.read();
            let Some(project) = ide.projects().get(ix) else {
                return;
            };
            let dirty = project.handle(ide.frontend()).map_or(0, |w| w.read().dirty_count());
            (dirty, project.name().to_string(), project.path().to_path_buf())
        };
        if dirty == 0 {
            let confirmed = prompts::confirm_close_project(&name, window, cx);
            cx.spawn_in(window, async move |this, cx| {
                if confirmed.await {
                    let _ = this.update_in(cx, |this, window, cx| this.remove_project_at(&path, window, cx));
                }
            })
            .detach();
            return;
        }
        let message = format!("Save changes to {dirty} file(s) in {name} before closing it?");
        let answer = prompts::ask_to_save(&message, "Save All", window, cx);
        let events = self.ide.read().events().clone();
        cx.spawn_in(window, async move |this, cx| {
            let workspace = || this.update(cx, |this, _| this.handle_by_path(&path)).ok().flatten().into_iter().collect();
            if close_guard::saved_or_discarded(answer, workspace, events).await {
                let _ = this.update_in(cx, |this, window, cx| this.remove_project_at(&path, window, cx));
            }
        })
        .detach();
    }

    /// Remove the project at `path`, if it is still open: the list may have changed
    /// while the user was asked.
    fn remove_project_at(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let ix = self.ide.read().projects().iter().position(|p| p.path() == path);
        if let Some(ix) = ix {
            self.remove_project(ix, window, cx);
        }
    }

    /// The workspace of the project at `path`, as this window holds it.
    fn handle_by_path(&self, path: &Path) -> Option<WorkspaceHandle> {
        let ide = self.ide.read();
        ide.projects().iter().find(|p| p.path() == path).and_then(|p| p.handle(ide.frontend()))
    }

    fn remove_project(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let neighbour = {
            let ide = self.ide.read();
            let shown_next = match ide.active() == Some(ix) {
                true if ix + 1 < ide.projects().len() => Some(ix + 1),
                true => ix.checked_sub(1),
                false => None,
            };
            shown_next.map(|next| ide.projects()[next].path().to_path_buf())
        };
        if let Err(error) = self.ide.update(|ide| ide.close_project(ix)) && let Some(path) = neighbour {
            self.report_open_error(&path, &error, cx);
        }
        self.sync(window, cx);
    }
}
