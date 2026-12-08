//! The project's git branch: keeping the status bar current, the picker that
//! opens from it, and switching.

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::*;

use super::Workspace;
use crate::panels::branch_picker::{self, BranchChoice, BranchPicker};
use crate::ui::palette::{Palette, PaletteEvent};

impl Workspace {
    /// Open the branch picker above the branch button, or close it when it is open.
    pub(super) fn toggle_branch_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let anchor = self.branch_anchor.clone();
        if self.close_status_popup(&anchor, cx) {
            return;
        }
        let Some(solution) = self.solution.clone() else {
            return;
        };
        let current = self.branch.as_ref().map(|b| b.to_string());
        let picker = cx.new(|cx| Palette::new(BranchPicker::new(solution.dir.clone(), current), window, cx));
        let subscription = cx.subscribe_in(&picker, window, |this, _, event: &PaletteEvent<BranchChoice>, window, cx| {
            this.status_popup = None;
            match event {
                PaletteEvent::Chosen(BranchChoice::Switch(branch)) if this.branch.as_deref() == Some(branch.as_str()) => {
                    this.focus_default(window, cx)
                }
                PaletteEvent::Chosen(BranchChoice::Switch(branch)) => this.switch_branch(branch.clone(), window, cx),
                PaletteEvent::Chosen(BranchChoice::OpenWorktree(path)) => {
                    if let Some(solution) = &this.solution {
                        let target = branch_picker::worktree_target(&solution.path, path);
                        this.open_project(target, cx);
                    }
                }
                PaletteEvent::Dismissed => this.focus_default(window, cx),
            }
            cx.notify();
        });
        picker.update(cx, |p, cx| p.focus(window, cx));
        self.open_status_popup(anchor, picker.into(), subscription, cx);
    }

    /// `git switch` in the background; the watcher then reloads the files that changed.
    fn switch_branch(&mut self, branch: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(solution) = self.solution.clone() else { return };
        let dirty = self.dirty_count();
        if dirty > 0 {
            self.status = format!("Save or discard your changes ({dirty} unsaved file(s)) before switching branches").into();
            cx.notify();
            return;
        }
        self.status = format!("Switching to {branch}...").into();
        cx.notify();
        let dir = solution.dir.clone();
        let target = branch.clone();
        let task = cx.background_spawn(async move {
            let root = crate::git::repo_root(&dir).ok_or_else(|| "Not a git repository".to_string())?;
            crate::git::switch(&root, &target)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(()) => {
                        this.branch = Some(branch.clone().into());
                        this.status = format!("Switched to {branch}").into();
                        this.rescan_tree(false, cx);
                        if let Some((changes, _)) = &this.changes {
                            changes.update(cx, |c, cx| c.refresh(cx));
                        }
                    }
                    Err(error) => {
                        this.status = "Could not switch branch".into();
                        let _ = window.prompt(PromptLevel::Warning, &format!("Could not switch to {branch}"), Some(&error), &["OK"], cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Keep [`Self::branch`] current. `.git` is often outside the watched folders and
    /// ignored by the watcher, so poll HEAD instead (two tiny reads every two seconds).
    pub(super) fn watch_branch(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        self.branch_poll = Some(cx.spawn(async move |this, cx| {
            loop {
                let dir = dir.clone();
                let branch = cx.background_spawn(async move { crate::git::current_branch(&dir) }).await.map(SharedString::from);
                let Ok(()) = this.update(cx, |this, cx| {
                    if this.branch != branch {
                        this.branch = branch;
                        cx.notify();
                    }
                }) else {
                    return;
                };
                cx.background_executor().timer(Duration::from_secs(2)).await;
            }
        }));
    }
}
