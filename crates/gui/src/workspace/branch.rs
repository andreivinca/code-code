//! The branch picker that opens from the status bar's branch button, and what
//! choosing in it does: switch branch, or open another worktree as a project.

use code_code_core::workspace::{Command, Reply};
use gpui_kit::*;

use super::WorkspaceView;
use crate::panels::branch_picker::{BranchChoice, BranchPicker};
use crate::ui::palette::{Palette, PaletteEvent};

impl WorkspaceView {
    /// Open the branch picker above the branch button, or close it when it is open.
    pub(super) fn toggle_branch_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let anchor = self.branch_anchor.clone();
        if self.close_status_popup(&anchor, cx) {
            return;
        }
        let (has_project, current) = {
            let workspace = self.model.read();
            (workspace.project_info().is_some(), workspace.branch().map(str::to_string))
        };
        if !has_project {
            return;
        }
        let picker = cx.new(|cx| Palette::new(BranchPicker::new(self.model.downgrade(), current), window, cx));
        let subscription = cx.subscribe_in(&picker, window, |this, _, event: &PaletteEvent<BranchChoice>, window, cx| {
            this.status_popup = None;
            match event {
                PaletteEvent::Chosen(BranchChoice::Switch(branch)) if this.model.read().branch() == Some(branch.as_str()) => {
                    this.focus_default(window, cx)
                }
                PaletteEvent::Chosen(BranchChoice::Switch(branch)) => this.switch_branch(branch.clone(), window, cx),
                PaletteEvent::Chosen(BranchChoice::OpenWorktree(path)) => {
                    this.send_then(Command::WorktreeProject { worktree: path.clone() }, window, cx, |this, reply, _, cx| {
                        if let Reply::Path(target) = reply {
                            this.open_project(target, cx);
                        }
                    });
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
        let task = self.model.send(Command::SwitchBranch { branch: branch.clone() });
        self.reconcile(window, cx);
        cx.spawn_in(window, async move |_, cx| {
            if let Err(error) = task.await {
                let _ = cx.update(|window, cx| {
                    let _ = window.prompt(PromptLevel::Warning, &format!("Could not switch to {branch}"), Some(&format!("{error:#}")), &["OK"], cx);
                });
            }
        })
        .detach();
    }
}
