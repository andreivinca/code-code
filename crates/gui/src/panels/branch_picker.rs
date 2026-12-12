//! The branch picker, opened from the branch in the status bar: switch the
//! project's branch, or open another git worktree of the repository as a project.

use std::path::PathBuf;

use gpui_kit::component::command::CommandItem;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use code_code_core::git::Worktree;
use code_code_core::handle::WeakWorkspaceHandle;
use code_code_core::paths::same_path;
use code_code_core::workspace::{Command, RepoBranches, Reply};
use crate::ui::palette::{Palette, PaletteDelegate, PaletteLayout, PaletteRow};

/// What the user picked.
#[derive(Clone)]
pub enum BranchChoice {
    /// `git switch` to this branch in the project's worktree.
    Switch(String),
    /// Open this worktree (its top folder) as a project.
    OpenWorktree(PathBuf),
}

/// A row of the picker.
enum Entry {
    Worktree(Worktree),
    Branch(String),
}

/// The contents of the branch picker palette.
pub struct BranchPicker {
    /// The workspace whose project's repository is listed.
    workspace: WeakWorkspaceHandle,
    /// The top folder of the project's worktree.
    root: PathBuf,
    current: Option<String>,
    worktrees: Vec<Worktree>,
    branches: Vec<String>,
    loaded: bool,
}

impl BranchPicker {
    pub fn new(workspace: WeakWorkspaceHandle, current: Option<String>) -> Self {
        Self { workspace, root: PathBuf::new(), current, worktrees: Vec::new(), branches: Vec::new(), loaded: false }
    }

    /// Other worktrees first (switching to them is the point when agents work in them),
    /// then the branches; a branch checked out in another worktree opens that worktree.
    fn entries(&self) -> Vec<Entry> {
        let mut entries: Vec<Entry> = self.worktrees.iter().filter(|w| !same_path(&w.path, &self.root)).cloned().map(Entry::Worktree).collect();
        for branch in &self.branches {
            let elsewhere = self.worktrees.iter().any(|w| !same_path(&w.path, &self.root) && w.branch.as_deref() == Some(branch.as_str()));
            if !elsewhere {
                entries.push(Entry::Branch(branch.clone()));
            }
        }
        entries
    }
}

impl PaletteDelegate for BranchPicker {
    type Choice = BranchChoice;

    const ID: &'static str = "branch-picker";
    const LAYOUT: PaletteLayout = PaletteLayout { width: px(460.), max_height: px(360.), large: false, shrinks_with_window: false };

    fn opened(&mut self, cx: &mut Context<Palette<Self>>) {
        let Some(request) = self.workspace.upgrade().map(|workspace| workspace.send(Command::GitBranches)) else {
            return;
        };
        cx.spawn(async move |palette, cx| {
            let found = request.await;
            let _ = palette.update(cx, |palette, cx| {
                let this = palette.delegate_mut();
                if let Ok(Reply::Branches(Some(RepoBranches { root, worktrees, branches }))) = found {
                    (this.worktrees, this.branches, this.root) = (worktrees, branches, root);
                }
                this.loaded = true;
                cx.notify();
            });
        })
        .detach();
    }

    fn placeholder(&self) -> SharedString {
        "Switch branch or open a worktree".into()
    }

    fn rows(&self, _query: &str, cx: &App) -> Vec<PaletteRow<BranchChoice>> {
        let theme = cx.theme();
        let (fg, muted, primary) = (theme.foreground, theme.muted_foreground, theme.primary);
        self.entries()
            .into_iter()
            .map(|entry| {
                let (label, detail, icon, is_current) = match &entry {
                    Entry::Worktree(w) => (
                        w.branch.clone().unwrap_or_else(|| format!("({})", w.head)),
                        Some(w.path.display().to_string()),
                        Icon::new(IconName::FolderOpen),
                        false,
                    ),
                    Entry::Branch(b) => (b.clone(), None, Icon::new(gpui_kit::assets::IconName::GitBranch), self.current.as_deref() == Some(b.as_str())),
                };
                let choice = match entry {
                    Entry::Worktree(w) => BranchChoice::OpenWorktree(w.path),
                    Entry::Branch(b) => BranchChoice::Switch(b),
                };
                let keywords: Vec<String> = detail.iter().cloned().collect();
                let row_label = label.clone();
                let icon_color = if is_current {
                    primary
                } else {
                    muted
                };
                let item = CommandItem::new().label(label).keywords(keywords).child(move |_, _| {
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .child(icon.clone().small().text_color(icon_color))
                        .child(div().flex_none().text_color(fg).child(row_label.clone()))
                        .when_some(detail.clone(), |el, path| el.child(div().min_w_0().truncate().text_sm().text_color(muted).child(path)))
                        .when(is_current, |el| el.child(div().ml_auto().flex_none().text_xs().text_color(primary).child("current")))
                });
                PaletteRow { item, choice }
            })
            .collect()
    }

    fn empty_text(&self) -> &'static str {
        if self.loaded {
            "No matching branch or worktree"
        } else {
            "Reading branches..."
        }
    }
}
