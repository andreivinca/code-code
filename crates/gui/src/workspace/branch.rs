//! The branch picker that opens from the status bar's branch button, and what
//! choosing in it does: switch branch, or open another worktree as a project.

use gpui_kit::*;

use super::WorkspaceView;
use crate::panels::branch_picker::{self, BranchChoice, BranchPicker};
use crate::ui::palette::{Palette, PaletteEvent};

impl WorkspaceView {
    /// Open the branch picker above the branch button, or close it when it is open.
    pub(super) fn toggle_branch_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let anchor = self.branch_anchor.clone();
        if self.close_status_popup(&anchor, cx) {
            return;
        }
        let (dir, current) = {
            let workspace = self.model.read();
            (workspace.project().map(|p| p.dir().to_path_buf()), workspace.branch().map(str::to_string))
        };
        let Some(dir) = dir else {
            return;
        };
        let picker = cx.new(|cx| Palette::new(BranchPicker::new(dir, current), window, cx));
        let subscription = cx.subscribe_in(&picker, window, |this, _, event: &PaletteEvent<BranchChoice>, window, cx| {
            this.status_popup = None;
            match event {
                PaletteEvent::Chosen(BranchChoice::Switch(branch)) if this.model.read().branch() == Some(branch.as_str()) => {
                    this.focus_default(window, cx)
                }
                PaletteEvent::Chosen(BranchChoice::Switch(branch)) => this.switch_branch(branch.clone(), window, cx),
                PaletteEvent::Chosen(BranchChoice::OpenWorktree(path)) => {
                    let target = this.model.read().project().map(|project| branch_picker::worktree_target(project.path(), path));
                    if let Some(target) = target {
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

    /// Switch branch; when git refuses, say why.
    fn switch_branch(&mut self, branch: String, window: &mut Window, cx: &mut Context<Self>) {
        let task = self.update_model(|w| w.switch_branch(branch.clone()), window, cx);
        cx.spawn_in(window, async move |_, cx| {
            if let Err(error) = task.await {
                let _ = cx.update(|window, cx| {
                    let _ = window.prompt(PromptLevel::Warning, &format!("Could not switch to {branch}"), Some(&error), &["OK"], cx);
                });
            }
        })
        .detach();
    }
}
