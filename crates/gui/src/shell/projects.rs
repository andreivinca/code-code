//! The projects, as the window opens, shows and closes them. Closing one asks first.

use std::path::{Path, PathBuf};

use code_code_core::Ide;
use code_code_core::ide::{ProjectRef, ProjectReview};
use code_code_core::plugin::remote::{Opening, ReviewedClose, removal_detail};
use code_code_core::runtime::LocalFuture;
use gpui_kit::*;

use super::Shell;
use crate::ui::prompts::{self, SaveChoice};
use crate::workspace::WorkspaceView;

impl Shell {
    /// What the menu entries that open a project file (`Open .net Solution...`) of `machine`
    /// open (`None` for this one): its plugins', which know its projects.
    pub(crate) fn project_file_openings(&self, machine: Option<&str>) -> Vec<Opening> {
        let ide = self.ide.read();
        match machine {
            Some(machine) => ide.machine(machine).map(|machine| machine.project_file_openings()).unwrap_or_default(),
            None => ide.plugins().project_file_openings(),
        }
    }

    /// The project `view` shows a workspace of: its original or one its threads work
    /// in; `None` for the start page.
    pub(super) fn project_of(&self, view: &Entity<WorkspaceView>, cx: &App) -> Option<usize> {
        let id = view.read(cx).model().id();
        self.ide.read().owner_of(id).map(|(ix, _)| ix)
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
        let opening = self.ide.update(|ide| ide.open_here(path.clone()));
        cx.spawn_in(window, async move |this, cx| {
            let opened = opening.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Err(error) = opened {
                    this.report_open_error(&path, &error, cx);
                }
                this.sync(window, cx);
            });
        })
        .detach();
    }

    /// Show the memory of the project at `ix` in `view`, one of its workspaces, once the
    /// project's machine says where it is.
    pub(super) fn open_project_memory(&mut self, ix: usize, view: Entity<WorkspaceView>, window: &mut Window, cx: &mut Context<Self>) {
        let locating = self.ide.read().project_memory_file(ix);
        self.open_located(locating, "Could not open the project's memory", view, window, cx);
    }

    /// Show the settings of the notifications the user's phone gets from this machine in `view`.
    pub(super) fn open_phone_notifications(&mut self, view: Entity<WorkspaceView>, window: &mut Window, cx: &mut Context<Self>) {
        let locating = self.ide.read().phone_notifications_file();
        self.open_located(locating, "Could not open the phone's notification settings", view, window, cx);
    }

    /// Open in `view` the file `locating` finds; `failure` heads what the user is told when
    /// it finds none.
    fn open_located(&mut self, locating: LocalFuture<anyhow::Result<PathBuf>>, failure: &'static str, view: Entity<WorkspaceView>, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let located = locating.await;
            let _ = this.update_in(cx, |this, window, cx| match located {
                Ok(path) => view.update(cx, |view, cx| view.open_file(path, window, cx)),
                Err(error) => this.show_error(failure, &format!("{error:#}"), cx),
            });
        })
        .detach();
    }

    /// Tell the user a project did not open.
    pub(super) fn report_open_error(&self, path: &Path, error: &anyhow::Error, cx: &mut App) {
        self.show_error(&format!("Could not open {}", path.display()), &format!("{error:#}"), cx);
    }

    /// Close a project, asking first: whether to save the unsaved changes of all its
    /// workspaces, as its machine reviewed them, or else whether to close it at all.
    /// The project asked about is the one closed, however the list changes meanwhile,
    /// and only as the user answered about what was reviewed.
    pub fn close_project_at(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((name, owner, detail)) = self.ide.read().projects().get(ix).map(|project| (project.name().to_string(), project.reference(), removal_detail(project.tests_of()))) else {
            return;
        };
        let ide = self.ide.clone();
        cx.spawn_in(window, async move |this, cx| {
            let review = match Ide::review_project(&ide, owner.clone()).await {
                Ok(review) => review,
                Err(error) => {
                    let _ = this.update(cx, |this, cx| this.show_error(&format!("Could not close {name}"), &format!("{error:#}"), cx));
                    return;
                }
            };
            let Ok(asked) = this.update_in(cx, |_, window, cx| ask_to_close(&name, detail, &review, window, cx)) else {
                return;
            };
            let Some(how) = asked.await else {
                return;
            };
            let closed = Ide::close_as_reviewed(&ide, &review, how).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Err(error) = closed {
                    this.report_close_error(&owner, &name, &error, cx);
                }
                this.sync(window, cx);
            });
        })
        .detach();
    }

    /// Tell the user closing `project` failed: it is still listed, or it closed but the
    /// project shown after it could not open.
    fn report_close_error(&self, project: &ProjectRef, name: &str, error: &anyhow::Error, cx: &mut App) {
        let ide = self.ide.read();
        match ide.index_of(project) {
            Ok(_) => self.show_error(&format!("Could not close {name}"), &format!("{error:#}"), cx),
            Err(_) => {
                let shown = ide.active().map(|ix| ide.projects()[ix].path().to_path_buf()).unwrap_or_default();
                self.report_open_error(&shown, error, cx);
            }
        }
    }
}

/// Ask whether to close the project `name` as `review` found it: with nothing unsaved,
/// whether to close it at all, which does what `detail` says; else whether to save what is unsaved first, naming where
/// it is. `None` when the user cancels.
fn ask_to_close(name: &str, detail: String, review: &ProjectReview, window: &mut Window, cx: &mut App) -> impl Future<Output = Option<ReviewedClose>> + use<> {
    let unsaved = review.unsaved();
    let mut places: Vec<String> = Vec::new();
    for document in &unsaved {
        if !places.contains(&document.place) {
            places.push(document.place.clone());
        }
    }
    let message = format!("Save changes to {} file(s) in {name} ({}) before closing it?", unsaved.len(), places.join(", "));
    let confirmed = unsaved.is_empty().then(|| prompts::confirm_close_project(name, detail, window, cx));
    let answer = (!unsaved.is_empty()).then(|| prompts::ask_to_save(&message, "Save All", window, cx));
    async move {
        if let Some(confirmed) = confirmed {
            return confirmed.await.then_some(ReviewedClose::Save);
        }
        match answer?.await {
            SaveChoice::Save => Some(ReviewedClose::Save),
            SaveChoice::Discard => Some(ReviewedClose::Discard),
            SaveChoice::Cancel => None,
        }
    }
}
