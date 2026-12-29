//! The Changes panel: the git working tree's changed files as a folder tree or a list.
//! Clicking a file asks the workspace to show its diff; so does showing one from
//! elsewhere (a chat's changed files), which selects it. A row's context menu shows its
//! file in the explorer, and reverts it, or every file in its folder.

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::ButtonGroup;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::tree::{TreeItem, TreeState, tree};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use code_code_core::git::{Change, ChangeKind, ChangeNode, change_tree};
use code_code_core::handle::WeakWorkspaceHandle;
use code_code_core::paths::same_path;
use code_code_core::state::{ChangesLayout, SharedState};
use code_code_core::workspace::{Command, RepoChanges, Reply};
use crate::theme;
use crate::ui::{buttons, icons, panel_header, tree_row};

/// What the id of a changed file's row starts with; its index into the changes follows.
const FILE_ID_PREFIX: &str = "cf:";

/// What the id of a folder's row starts with; its path in the repository follows.
const FOLDER_ID_PREFIX: &str = "cd:";

pub enum ChangesEvent {
    OpenDiff(Change),
    /// The user asked to show the file at this path in the explorer.
    Reveal(PathBuf),
    /// The user asked to revert these changes.
    Revert(Vec<Change>),
    /// The user chose this layout; the panel shows it once the window remembers it.
    LayoutChosen(ChangesLayout),
}

pub struct ChangesPanel {
    /// The workspace whose project's repository is shown.
    workspace: WeakWorkspaceHandle,
    root: Option<PathBuf>,
    changes: Vec<Change>,
    tree: Entity<TreeState>,
    /// Where the layout is remembered; an agent may change it too.
    state: SharedState,
    /// The layout the rows of `tree` were made for.
    layout: ChangesLayout,
    loaded: bool,
    refreshing: bool,
    /// Refresh again once the running one finishes.
    stale: bool,
    /// The file to select and show the diff of once the changes are read: this one
    /// when it is among them, else the first; `None` while none is asked for.
    wanted: Option<Option<PathBuf>>,
    _poll: Task<()>,
}

impl EventEmitter<ChangesEvent> for ChangesPanel {}

impl ChangesPanel {
    pub fn new(workspace: WeakWorkspaceHandle, state: SharedState, cx: &mut Context<Self>) -> Self {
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
        let layout = state.borrow().window.changes_layout;
        let mut this = Self {
            workspace,
            root: None,
            changes: Vec::new(),
            tree,
            state,
            layout,
            loaded: false,
            refreshing: false,
            stale: false,
            wanted: None,
            _poll: poll,
        };
        this.refresh(cx);
        this
    }

    /// Give the keyboard to the list of the changes, while there are any.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        if !self.changes.is_empty() {
            self.tree.update(cx, |tree, cx| tree.focus(window, cx));
        }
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

    /// Ask the workspace for the status again; what was read last stays while the
    /// workspace cannot be asked.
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
            let answer = request.await;
            let _ = this.update(cx, |this, cx| {
                this.refreshing = false;
                let read = if let Ok(Reply::Changes(repo)) = answer {
                    this.take(repo, cx);
                    true
                } else {
                    false
                };
                if std::mem::take(&mut this.stale) {
                    this.refresh(cx);
                } else if read {
                    this.show_wanted(cx);
                }
            });
        })
        .detach();
    }

    /// Show `repo`, the repository's changes as just read; `None` outside a repository.
    fn take(&mut self, repo: Option<RepoChanges>, cx: &mut Context<Self>) {
        self.loaded = true;
        let (root, changes) = repo.map(|repo| (Some(repo.root), repo.changes)).unwrap_or_default();
        if root != self.root || changes != self.changes {
            self.root = root;
            self.changes = changes;
            self.fill_rows(cx);
            cx.notify();
        }
    }

    /// Read the changes again, then select the file at `path` and show its diff; the
    /// first file when `path` is `None` or not among them.
    pub fn show_change(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        self.wanted = Some(path);
        self.refresh(cx);
    }

    /// Select the file [`Self::show_change`] asked for, revealed in the tree, and show
    /// its diff.
    fn show_wanted(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.wanted.take() else {
            return;
        };
        let ix = path.and_then(|path| self.changes.iter().position(|change| same_path(&change.path, &path))).unwrap_or(0);
        let Some(change) = self.changes.get(ix).cloned() else {
            return;
        };
        let id = SharedString::from(file_id(ix));
        self.tree.update(cx, |tree, cx| {
            tree.reveal_item(&id, ScrollStrategy::Center, cx);
            let row = tree.index_of(&id);
            tree.set_selected_index(row, cx);
        });
        cx.emit(ChangesEvent::OpenDiff(change));
    }

    /// Lay the rows out again if the remembered layout is not the one they have.
    fn follow_layout(&mut self, cx: &mut Context<Self>) {
        let layout = self.state.borrow().window.changes_layout;
        if layout != self.layout {
            self.layout = layout;
            self.fill_rows(cx);
            cx.notify();
        }
    }

    /// Make the rows of the changes, in the panel's layout.
    fn fill_rows(&mut self, cx: &mut Context<Self>) {
        let items = match self.layout {
            ChangesLayout::Tree => build_tree(&self.changes),
            ChangesLayout::List => build_list(&self.changes),
        };
        self.tree.update(cx, |t, cx| t.set_items(items, cx));
    }

    /// The switcher between the list and the tree of the changes.
    fn render_layout_switch(&self, cx: &mut Context<Self>) -> ButtonGroup {
        let list = self.layout == ChangesLayout::List;
        ButtonGroup::new("changes-layout")
            .child(buttons::switch_button("changes-as-list", AssetIcon::List, "View as List", list, cx))
            .child(buttons::switch_button("changes-as-tree", AssetIcon::ListTree, "View as Tree", !list, cx))
            .on_click(cx.listener(|_, clicked: &Vec<usize>, _, cx| {
                let layout = if clicked.contains(&0) {
                    ChangesLayout::List
                } else {
                    ChangesLayout::Tree
                };
                cx.emit(ChangesEvent::LayoutChosen(layout));
            }))
    }

    /// The changes the row `id` stands for: its file's, or those of every file in its folder.
    fn changes_of_row(&self, id: &str) -> Vec<Change> {
        if let Some(change) = change_index(id).and_then(|ix| self.changes.get(ix)) {
            return vec![change.clone()];
        }
        let Some(folder) = id.strip_prefix(FOLDER_ID_PREFIX) else {
            return Vec::new();
        };
        self.changes.iter().filter(|change| change.rel.starts_with(folder)).cloned().collect()
    }

    fn on_click(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(change) = change_index(id).and_then(|i| self.changes.get(i)) {
            cx.emit(ChangesEvent::OpenDiff(change.clone()));
        }
    }
}

impl Render for ChangesPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_layout(cx);
        let layout_switch = self.render_layout_switch(cx);
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        // How many files changed shows on the Changes tab, so only the other states are told here.
        let status = match (&self.root, self.changes.len()) {
            (None, _) if !self.loaded => Some("Reading changes..."),
            (None, _) => Some("Not a git repository"),
            (Some(_), 0) => Some("No changes"),
            (Some(_), _) => None,
        };
        let kinds: Vec<ChangeKind> = self.changes.iter().map(|c| c.kind).collect();
        // In the list, each file's folder shows beside its name.
        let folders: Option<Vec<SharedString>> = (self.layout == ChangesLayout::List)
            .then(|| self.changes.iter().map(|c| c.rel.rsplit_once('/').map_or("", |(folder, _)| folder).to_string().into()).collect());
        let weak = cx.weak_entity();
        let menu_weak = weak.clone();
        v_flex()
            .size_full()
            .child(
                panel_header::header(cx)
                    .px_1()
                    .gap_1()
                    .text_sm()
                    .child(layout_switch)
                    .child(div().flex_1().min_w_0().truncate().text_color(muted).children(status))
                    .child(
                        buttons::icon_button("refresh-changes", IconName::RefreshCw, "Refresh", cx)
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    ),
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
                        None => (Icon::new(tree_row::folder_icon(entry)), rgb(theme::FOLDER).into()),
                    };
                    let folder = file.and_then(|_| change_index(&id)).and_then(|i| folders.as_ref().map(|folders| folders[i].clone()));
                    let chevron = folders.is_none().then(|| tree_row::chevron(entry, muted));
                    let weak = weak.clone();
                    tree_row::row(ix, entry)
                        .selected(selected)
                        .child(
                            h_flex()
                                .w_full()
                                .gap_1()
                                .children(chevron)
                                .child(icon.small().text_color(icon_color))
                                .child(
                                    div()
                                        .when(folder.is_none(), |d| d.flex_1())
                                        .min_w_0()
                                        .truncate()
                                        .when(file == Some(ChangeKind::Deleted), |d| d.line_through().text_color(muted))
                                        .child(item.label.clone()),
                                )
                                .when_some(folder, |el, folder| {
                                    el.child(div().flex_1().min_w_0().truncate().text_xs().text_color(muted).child(folder))
                                })
                                .when_some(file, |el, kind| {
                                    el.child(div().flex_none().pr_2().text_xs().text_color(kind_color(kind)).child(kind.letter()))
                                }),
                        )
                        .on_click(move |_, _, cx| {
                            let id = id.clone();
                            let _ = weak.update(cx, |this, cx| this.on_click(&id, cx));
                        })
                })
                .context_menu(move |_, entry, menu, _, cx| {
                    let id = &entry.item().id;
                    let changes = menu_weak.read_with(cx, |this, _| this.changes_of_row(id)).unwrap_or_default();
                    let file = change_index(id).and_then(|_| changes.first());
                    let weak = menu_weak.clone();
                    menu.when_some(file, |menu, change| {
                        let (weak, path) = (weak.clone(), change.path.clone());
                        let is_deleted = change.kind == ChangeKind::Deleted;
                        menu.item(PopupMenuItem::new("Reveal in Explorer").disabled(is_deleted).on_click(move |_, _, cx| {
                            let path = path.clone();
                            let _ = weak.update(cx, |_, cx| cx.emit(ChangesEvent::Reveal(path)));
                        }))
                        .separator()
                    })
                    .item(PopupMenuItem::new("Revert").disabled(changes.is_empty()).on_click(move |_, _, cx| {
                        let changes = changes.clone();
                        let _ = weak.update(cx, |_, cx| cx.emit(ChangesEvent::Revert(changes)));
                    }))
                })))
            })
    }
}

fn kind_color(kind: ChangeKind) -> Hsla {
    rgb(match kind {
        ChangeKind::Modified => theme::MODIFIED,
        ChangeKind::Added | ChangeKind::Untracked => theme::ADDED,
        ChangeKind::Deleted => theme::DELETED,
        ChangeKind::Renamed => theme::RENAMED,
        ChangeKind::Conflicted => theme::ERROR,
    })
    .into()
}

/// The index into the changes that a file row's id (`cf:<index>`) carries.
fn change_index(id: &str) -> Option<usize> {
    id.strip_prefix(FILE_ID_PREFIX).and_then(|i| i.parse().ok())
}

/// The id of the row of the changed file at `ix` of the changes.
fn file_id(ix: usize) -> String {
    format!("{FILE_ID_PREFIX}{ix}")
}

/// The id of the row of the folder at `path` of the repository ("src/Api/").
fn folder_id(path: &str) -> String {
    format!("{FOLDER_ID_PREFIX}{path}")
}

/// The changed files one after the other, as git lists them.
fn build_list(changes: &[Change]) -> Vec<TreeItem> {
    changes
        .iter()
        .enumerate()
        .map(|(ix, change)| {
            let name = change.rel.rsplit_once('/').map_or(change.rel.as_str(), |(_, name)| name);
            TreeItem::new(file_id(ix), name.to_string())
        })
        .collect()
}

/// Folders and files of the changes, every folder expanded; a chain of folders with
/// one child each collapses into one row ("src/Api/Controllers"), as in VS Code.
fn build_tree(changes: &[Change]) -> Vec<TreeItem> {
    fn items(nodes: Vec<ChangeNode>) -> Vec<TreeItem> {
        nodes
            .into_iter()
            .map(|node| match node {
                ChangeNode::Folder { path, label, children } => TreeItem::new(folder_id(&path), label).children(items(children)).expanded(true),
                ChangeNode::File { ix, name } => TreeItem::new(file_id(ix), name),
            })
            .collect()
    }
    items(change_tree(changes.iter().map(|change| change.rel.as_str()).enumerate()))
}

#[cfg(test)]
mod tests {
    use super::{build_list, build_tree};
    use code_code_core::git::{Change, ChangeKind};

    #[test]
    fn compacts_single_child_folders() {
        let change = |rel: &str| Change { path: rel.into(), rel: rel.into(), kind: ChangeKind::Modified, original: None };
        let items = build_tree(&[change("src/Api/Controllers/A.cs"), change("src/Api/Controllers/B.cs"), change("README.md")]);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].label.as_ref(), "src/Api/Controllers");
        assert_eq!(items[0].children.len(), 2);
        assert_eq!(items[1].label.as_ref(), "README.md");
    }

    #[test]
    fn lists_files_by_name_in_git_order() {
        let change = |rel: &str| Change { path: rel.into(), rel: rel.into(), kind: ChangeKind::Modified, original: None };
        let items = build_list(&[change("src/Api/A.cs"), change("README.md")]);
        let labels: Vec<&str> = items.iter().map(|item| item.label.as_ref()).collect();
        assert_eq!(labels, ["A.cs", "README.md"]);
        assert!(items.iter().all(|item| item.children.is_empty()));
    }
}
