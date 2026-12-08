//! The branch picker, opened from the branch in the status bar: switch the
//! project's branch, or open another git worktree of the repository as a project.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::component::command::{Command, CommandItem, CommandState};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::git::{self, Worktree};
use crate::solution::same_path;

pub enum BranchPickerEvent {
    /// `git switch` to this branch in the project's worktree.
    Switch(String),
    /// Open this worktree (its top folder) as a project.
    OpenWorktree(PathBuf),
    Dismiss,
}

#[derive(Clone)]
enum Choice {
    Worktree(Worktree),
    Branch(String),
}

pub struct BranchPicker {
    state: Entity<CommandState>,
    /// The top folder of the project's worktree.
    root: PathBuf,
    current: Option<String>,
    worktrees: Vec<Worktree>,
    branches: Vec<String>,
    loaded: bool,
}

impl EventEmitter<BranchPickerEvent> for BranchPicker {}

impl BranchPicker {
    pub fn new(dir: PathBuf, current: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = cx.new(|cx| CommandState::new(window, cx));
        let task = cx.background_spawn(async move {
            let root = git::repo_root(&dir)?;
            Some((git::worktrees(&root), git::branches(&root), root))
        });
        cx.spawn(async move |this, cx| {
            let found = task.await;
            let _ = this.update(cx, |this, cx| {
                if let Some((worktrees, branches, root)) = found {
                    (this.worktrees, this.branches, this.root) = (worktrees, branches, root);
                }
                this.loaded = true;
                cx.notify();
            });
        })
        .detach();
        Self { state, root: PathBuf::new(), current, worktrees: Vec::new(), branches: Vec::new(), loaded: false }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |state, cx| state.focus(window, cx));
    }

    /// Other worktrees first (switching to them is the point when agents work in them),
    /// then the branches; a branch checked out in another worktree opens that worktree.
    fn choices(&self) -> Vec<Choice> {
        let mut choices: Vec<Choice> = self.worktrees.iter().filter(|w| !same_path(&w.path, &self.root)).cloned().map(Choice::Worktree).collect();
        for branch in &self.branches {
            let elsewhere = self.worktrees.iter().any(|w| !same_path(&w.path, &self.root) && w.branch.as_deref() == Some(branch.as_str()));
            if !elsewhere {
                choices.push(Choice::Branch(branch.clone()));
            }
        }
        choices
    }
}

impl Render for BranchPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (fg, muted, primary, popover, border) = (theme.foreground, theme.muted_foreground, theme.primary, theme.popover, theme.border);
        let choices = Rc::new(self.choices());
        let current = self.current.clone();
        let items = choices.iter().map(|choice| {
            let (label, detail, icon, is_current) = match choice {
                Choice::Worktree(w) => (
                    w.branch.clone().unwrap_or_else(|| format!("({})", w.head)),
                    Some(w.path.display().to_string()),
                    Icon::new(IconName::FolderOpen),
                    false,
                ),
                Choice::Branch(b) => (b.clone(), None, Icon::new(gpui_kit::assets::IconName::GitBranch), current.as_deref() == Some(b.as_str())),
            };
            let keywords: Vec<String> = detail.iter().cloned().collect();
            let row_label = label.clone();
            CommandItem::new().label(label).keywords(keywords).child(move |_, _| {
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .child(icon.clone().small().text_color(if is_current { primary } else { muted }))
                    .child(div().flex_none().text_color(fg).child(row_label.clone()))
                    .when_some(detail.clone(), |el, path| el.child(div().min_w_0().truncate().text_sm().text_color(muted).child(path)))
                    .when(is_current, |el| el.child(div().ml_auto().flex_none().text_xs().text_color(primary).child("current")))
            })
        });

        let weak = cx.weak_entity();
        let (on_confirm, on_cancel) = (weak.clone(), weak.clone());
        let confirm_choices = choices.clone();
        let current_for_confirm = self.current.clone();
        let loaded = self.loaded;
        let command = Command::new(&self.state)
            .bordered(false)
            .max_h(px(360.))
            .placeholder("Switch branch or open a worktree")
            .items(items)
            .empty(move |_, _, _| div().p_3().text_sm().child(if loaded { "No matching branch or worktree" } else { "Reading branches..." }))
            .on_confirm(move |index, _, cx| {
                let event = match confirm_choices.get(index.row) {
                    Some(Choice::Worktree(w)) => BranchPickerEvent::OpenWorktree(w.path.clone()),
                    Some(Choice::Branch(b)) if current_for_confirm.as_deref() == Some(b.as_str()) => BranchPickerEvent::Dismiss,
                    Some(Choice::Branch(b)) => BranchPickerEvent::Switch(b.clone()),
                    None => return,
                };
                let _ = on_confirm.update(cx, |_, cx| cx.emit(event));
            })
            .on_cancel(move |_, cx| {
                let _ = on_cancel.update(cx, |_, cx| cx.emit(BranchPickerEvent::Dismiss));
            });

        v_flex()
            .id("branch-picker")
            .occlude()
            .w(px(460.))
            .p_1()
            .bg(popover)
            .border_1()
            .border_color(border)
            .rounded(px(10.))
            .shadow_lg()
            .capture_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(BranchPickerEvent::Dismiss);
                }
            }))
            .child(command)
    }
}

/// The file to open for `solution` in another worktree: the same solution there, or the folder.
pub fn worktree_target(solution: &Path, worktree: &Path) -> PathBuf {
    git::same_file_in_worktree(solution, worktree).unwrap_or_else(|| worktree.to_path_buf())
}
