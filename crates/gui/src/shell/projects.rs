//! The projects, as the window opens, shows and closes them. Closing one asks first.

use std::path::{Path, PathBuf};

use code_code_core::handle::WorkspaceHandle;
use code_code_core::plugin::remote::Opening;
use gpui_kit::*;

use super::close_guard::{self, Closing};
use super::Shell;
use crate::ui::prompts;
use crate::workspace::WorkspaceView;

/// Which project of the list a dialog is about, whatever happens to the list while it
/// is open: its machine (`None` for this one) and its path there.
#[derive(Clone)]
pub(super) struct ProjectKey {
    pub(super) machine: Option<String>,
    pub(super) path: PathBuf,
}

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
    /// whether to close it at all. The project asked about is the one closed, however
    /// the list changes meanwhile.
    pub fn close_project_at(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (dirty, name, project) = {
            let ide = self.ide.read();
            let Some(project) = ide.projects().get(ix) else {
                return;
            };
            let dirty = project.handle(ide.frontend()).map_or(0, |w| w.read().dirty_count());
            (dirty, project.name().to_string(), ProjectKey { machine: project.machine(), path: project.path().to_path_buf() })
        };
        if dirty == 0 {
            let confirmed = prompts::confirm_close_project(&name, window, cx);
            cx.spawn_in(window, async move |this, cx| {
                if confirmed.await {
                    let _ = this.update_in(cx, |this, window, cx| this.remove_project(&project, false, window, cx));
                }
            })
            .detach();
            return;
        }
        let message = format!("Save changes to {dirty} file(s) in {name} before closing it?");
        let answer = prompts::ask_to_save(&message, "Save All", window, cx);
        let events = self.ide.read().events().clone();
        cx.spawn_in(window, async move |this, cx| {
            let workspace = || this.update(cx, |this, _| this.handle_of(&project)).ok().flatten().into_iter().collect();
            if let Some(closing) = close_guard::saved_or_discarded(answer, workspace, events).await {
                let discard = closing == Closing::Discarding;
                let _ = this.update_in(cx, |this, window, cx| this.remove_project(&project, discard, window, cx));
            }
        })
        .detach();
    }

    /// The workspace of `project`, as this window holds it.
    fn handle_of(&self, project: &ProjectKey) -> Option<WorkspaceHandle> {
        let ide = self.ide.read();
        let ix = ide.project_at(project.machine.as_deref(), &project.path)?;
        ide.projects()[ix].handle(ide.frontend())
    }

    /// Take `project` off the list, if it is still there, throwing its unsaved changes
    /// away when `discard` says so. A remote project leaves once its machine closed it;
    /// the user is told when it does not.
    fn remove_project(&mut self, project: &ProjectKey, discard: bool, window: &mut Window, cx: &mut Context<Self>) {
        let closing = self.ide.update(|ide| {
            let ix = ide.project_at(project.machine.as_deref(), &project.path)?;
            Some((ide.projects()[ix].name().to_string(), ide.close_project(ix, discard)))
        });
        let Some((name, closing)) = closing else {
            return;
        };
        let project = project.clone();
        cx.spawn_in(window, async move |this, cx| {
            let closed = closing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Err(error) = closed {
                    this.report_close_error(&project, &name, &error, cx);
                }
                this.sync(window, cx);
            });
        })
        .detach();
        self.sync(window, cx);
    }

    /// Tell the user closing `project` failed: it is still listed, or it closed but the
    /// project shown after it could not open.
    fn report_close_error(&self, project: &ProjectKey, name: &str, error: &anyhow::Error, cx: &mut App) {
        let ide = self.ide.read();
        match ide.project_at(project.machine.as_deref(), &project.path) {
            Some(_) => self.show_error(&format!("Could not close {name}"), &format!("{error:#}"), cx),
            None => {
                let shown = ide.active().map(|ix| ide.projects()[ix].path().to_path_buf()).unwrap_or_default();
                self.report_open_error(&shown, error, cx);
            }
        }
    }
}
