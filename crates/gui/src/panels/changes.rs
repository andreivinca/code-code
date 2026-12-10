//! The Changes panel: the git working tree's changed files as a folder tree.
//! Clicking a file asks the workspace to show its diff.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::component::tree::{TreeItem, TreeState, tree};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use code_code_core::git::{Change, ChangeKind};
use code_code_core::handle::WeakWorkspaceHandle;
use code_code_core::workspace::{Command, RepoChanges, Reply};
use crate::theme;
use crate::ui::{buttons, icons, tree_row};

pub enum ChangesEvent {
    OpenDiff(Change),
}

pub struct ChangesPanel {
    /// The workspace whose project's repository is shown.
    workspace: WeakWorkspaceHandle,
    root: Option<PathBuf>,
    changes: Vec<Change>,
    tree: Entity<TreeState>,
    loaded: bool,
    refreshing: bool,
    /// Refresh again once the running one finishes.
    stale: bool,
    _poll: Task<()>,
}

impl EventEmitter<ChangesEvent> for ChangesPanel {}

impl ChangesPanel {
    pub fn new(workspace: WeakWorkspaceHandle, cx: &mut Context<Self>) -> Self {
        let tree = cx.new(|cx| TreeState::new(cx));
        // Commits, checkouts and stashes change the status without touching the
        // watched files, so look again now and then.
        let poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                if this.update(cx, |this, cx| this.refresh(cx)).is_err() {
                    return;
                }
            }
        });
        let mut this = Self { workspace, root: None, changes: Vec::new(), tree, loaded: false, refreshing: false, stale: false, _poll: poll };
        this.refresh(cx);
        this
    }

    pub fn count(&self) -> usize {
        self.changes.len()
    }

    /// The repository's top folder, once known.
    pub fn root(&self) -> Option<PathBuf> {
        self.root.clone()
    }

    /// Whether the folder is in a git repository (known after the first refresh).
    pub fn is_repo(&self) -> bool {
        self.root.is_some()
    }

    /// Ask the workspace for the status again.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.refreshing {
            self.stale = true;
            return;
        }
        let Some(request) = self.workspace.upgrade().map(|workspace| workspace.send(Command::GitChanges)) else {
            return;
        };
        self.refreshing = true;
        cx.spawn(async move |this, cx| {
            let result = match request.await {
                Ok(Reply::Changes(Some(RepoChanges { root, changes }))) => Some((root, changes)),
                _ => None,
            };
            let _ = this.update(cx, |this, cx| {
                this.refreshing = false;
                this.loaded = true;
                let (root, changes) = result.map(|(r, c)| (Some(r), c)).unwrap_or_default();
                if root != this.root || changes != this.changes {
                    this.root = root;
                    this.changes = changes;
                    let items = build_tree(&this.changes);
                    this.tree.update(cx, |t, cx| t.set_items(items, cx));
                    cx.notify();
                }
                if std::mem::take(&mut this.stale) {
                    this.refresh(cx);
                }
            });
        })
        .detach();
    }

    fn on_click(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(change) = change_index(id).and_then(|i| self.changes.get(i)) {
            cx.emit(ChangesEvent::OpenDiff(change.clone()));
        }
    }
}

impl Render for ChangesPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let summary = match (&self.root, self.changes.len()) {
            (None, _) if !self.loaded => "Reading changes...".to_string(),
            (None, _) => "Not a git repository".to_string(),
            (Some(_), 0) => "No changes".to_string(),
            (Some(_), 1) => "1 changed file".to_string(),
            (Some(_), n) => format!("{n} changed files"),
        };
        let kinds: Vec<ChangeKind> = self.changes.iter().map(|c| c.kind).collect();
        let weak = cx.weak_entity();
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .h(px(36.))
                    .flex_none()
                    .px_1()
                    .gap_1()
                    .border_b_1()
                    .border_color(border)
                    .text_sm()
                    .child(
                        buttons::icon_button("refresh-changes", IconName::RefreshCw, "Refresh")
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    )
                    .child(div().flex_1().min_w_0().truncate().text_color(muted).child(summary)),
            )
            .when(!self.changes.is_empty(), |el| {
                el.child(div().flex_1().min_h_0().text_sm().child(tree(&self.tree, move |ix, entry, selected, _, _| {
                    let item = entry.item();
                    let id = item.id.to_string();
                    let file = change_index(&id).and_then(|i| kinds.get(i).copied());
                    let (icon, icon_color) = match file {
                        Some(_) => {
                            let (icon, color) = icons::file_icon(&item.label);
                            (Icon::new(icon), color)
                        }
                        None => (
                            Icon::new(if entry.is_expanded() { IconName::FolderOpen } else { IconName::Folder }),
                            rgb(theme::FOLDER).into(),
                        ),
                    };
                    let chevron = tree_row::chevron(entry, muted);
                    let weak = weak.clone();
                    tree_row::row(ix, entry)
                        .selected(selected)
                        .child(
                            h_flex()
                                .w_full()
                                .gap_1()
                                .child(chevron)
                                .child(icon.small().text_color(icon_color))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .when(file == Some(ChangeKind::Deleted), |d| d.line_through().text_color(muted))
                                        .child(item.label.clone()),
                                )
                                .when_some(file, |el, kind| {
                                    el.child(div().flex_none().pr_2().text_xs().text_color(kind_color(kind)).child(kind.letter()))
                                }),
                        )
                        .on_click(move |_, _, cx| {
                            let id = id.clone();
                            let _ = weak.update(cx, |this, cx| this.on_click(&id, cx));
                        })
                })))
            })
    }
}

fn kind_color(kind: ChangeKind) -> Hsla {
    rgb(match kind {
        ChangeKind::Modified => theme::MODIFIED,
        ChangeKind::Added | ChangeKind::Untracked => 0x73c991,
        ChangeKind::Deleted => 0xc74e39,
        ChangeKind::Renamed => 0x6fa8dc,
        ChangeKind::Conflicted => theme::ERROR,
    })
    .into()
}

/// The index into the changes that a file row's id (`cf:<index>`) carries.
fn change_index(id: &str) -> Option<usize> {
    id.strip_prefix("cf:").and_then(|i| i.parse().ok())
}

/// Folders and files of the changes, every folder expanded; a chain of folders with
/// one child each collapses into one row ("src/Api/Controllers"), as in VS Code.
fn build_tree(changes: &[Change]) -> Vec<TreeItem> {
    #[derive(Default)]
    struct Dir {
        dirs: BTreeMap<String, Dir>,
        files: Vec<(String, usize)>,
    }
    let mut top = Dir::default();
    for (ix, change) in changes.iter().enumerate() {
        let mut parts: Vec<&str> = change.rel.split('/').collect();
        let name = parts.pop().unwrap_or_default().to_string();
        let mut dir = &mut top;
        for part in parts {
            dir = dir.dirs.entry(part.to_string()).or_default();
        }
        dir.files.push((name, ix));
    }
    fn items(dir: Dir, prefix: &str) -> Vec<TreeItem> {
        let mut out = Vec::new();
        for (name, mut sub) in dir.dirs {
            let mut label = name;
            while sub.files.is_empty() && sub.dirs.len() == 1 {
                let (next, inner) = sub.dirs.into_iter().next().unwrap_or_default();
                label = format!("{label}/{next}");
                sub = inner;
            }
            let path = format!("{prefix}{label}/");
            let children = items(sub, &path);
            out.push(TreeItem::new(format!("cd:{path}"), label).children(children).expanded(true));
        }
        for (name, ix) in dir.files {
            out.push(TreeItem::new(format!("cf:{ix}"), name));
        }
        out
    }
    items(top, "")
}

#[cfg(test)]
mod tests {
    use super::build_tree;
    use code_code_core::git::{Change, ChangeKind};

    #[test]
    fn compacts_single_child_folders() {
        let change = |rel: &str| Change { path: rel.into(), rel: rel.into(), kind: ChangeKind::Modified };
        let items = build_tree(&[change("src/Api/Controllers/A.cs"), change("src/Api/Controllers/B.cs"), change("README.md")]);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].label.as_ref(), "src/Api/Controllers");
        assert_eq!(items[0].children.len(), 2);
        assert_eq!(items[1].label.as_ref(), "README.md");
    }
}
