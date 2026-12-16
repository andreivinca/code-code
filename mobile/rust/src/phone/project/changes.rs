//! A project's Changes tab: the files changed in git, each opening in the
//! file viewer. Only their names come at first; a file comes when opened.
//! As the desktop's Changes panel shows them: in a list or a tree of their
//! folders, each with the letter of its change, a long press reverting a
//! file or all of a folder's; and here filtered by a part of their paths.

use std::collections::{BTreeMap, HashSet};

use agent_chat_ui::theme::Palette;
use code_code_core::plugin::remote::RemoteProjectInfo;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, Hsla, IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, Window, div, rgb,
};

use crate::machine::Machine;
use crate::phone::{Ask, ui};
use crate::tools::{self, Change, Changes};

/// The desktop's colors of the kinds of change (`code-code-gui`'s `theme`).
const MODIFIED: u32 = 0xe2c08d;
const ADDED: u32 = 0x73c991;
const DELETED: u32 = 0xc74e39;
const RENAMED: u32 = 0x6fa8dc;
const CONFLICTED: u32 = 0xe51400;

/// The project's changes.
pub(super) struct ChangesView {
    machine: Entity<Machine>,
    project: RemoteProjectInfo,
    shown: Shown,
    /// What the paths of the changes shown hold.
    filter: Entity<InputState>,
    layout: Layout,
    /// The folders of the tree whose rows are hidden, by their paths ("src/Api/").
    collapsed: HashSet<String>,
    /// Why the last revert failed.
    error: Option<String>,
    _filter: Subscription,
}

/// What the tab shows.
enum Shown {
    Loading,
    Changes(Changes),
    Failed(String),
}

/// How the changes are laid out, as the desktop's Changes panel offers them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    List,
    Tree,
}

/// A row of the tree of the changes.
#[derive(Debug, PartialEq, Eq)]
enum Node {
    /// A folder: its path in the repository ("src/Api/"), what its row says
    /// ("src/Api", a chain of folders of one child each), and what is in it.
    Folder { path: String, label: String, children: Vec<Node> },
    /// A changed file: where it is in the changes, and its name.
    File { ix: usize, name: String },
}

impl EventEmitter<Ask> for ChangesView {}

impl ChangesView {
    pub(super) fn new(machine: Entity<Machine>, project: RemoteProjectInfo, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter changes"));
        let filtered = cx.subscribe(&filter, |_, _, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                cx.notify();
            }
        });
        Self { machine, project, shown: Shown::Loading, filter, layout: Layout::Tree, collapsed: HashSet::new(), error: None, _filter: filtered }
    }

    /// Ask the machine for the changes again.
    pub(super) fn load(&mut self, cx: &mut Context<Self>) {
        let path = self.project.path.clone();
        let loading = self.machine.read(cx).with_session(move |session| tools::git_changes(session, path));
        cx.spawn(async move |this, cx| {
            let loaded = loading.await;
            let _ = this.update(cx, |this, cx| {
                this.error = None;
                this.shown = match loaded {
                    Ok(changes) => Shown::Changes(changes),
                    Err(err) => Shown::Failed(format!("{err:#}")),
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// Ask before reverting the `picked` changes, of what `name` names, as the
    /// desktop asks; then revert them.
    fn confirm_revert(&mut self, name: &str, picked: &[Change], window: &mut Window, cx: &mut Context<Self>) {
        let deletes = picked.iter().any(|change| matches!(change.kind.as_str(), "added" | "untracked" | "renamed"));
        let detail = match deletes {
            true => "They are lost. New files are deleted permanently.",
            false => "They are lost: the files go back to their last commit.",
        };
        let title = SharedString::from(format!("Revert the changes to {name}?"));
        let paths: Vec<String> = picked.iter().map(|change| change.path.clone()).collect();
        let view = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (view, paths) = (view.clone(), paths.clone());
            alert.title(title.clone()).description(detail).show_cancel(true).ok_text("Revert").ok_variant(ButtonVariant::Danger).on_ok(move |_, _, cx| {
                let _ = view.update(cx, |this, cx| this.revert(paths.clone(), cx));
                true
            })
        });
    }

    /// Revert the changes of the files at `paths`; the changes left are shown.
    fn revert(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        let project = self.project.path.clone();
        let reverting = self.machine.read(cx).with_session(move |session| tools::revert_git_changes(session, project, paths));
        cx.spawn(async move |this, cx| {
            let reverted = reverting.await;
            let _ = this.update(cx, |this, cx| {
                match reverted {
                    Ok(changes) => {
                        this.error = None;
                        this.shown = Shown::Changes(changes);
                    }
                    Err(err) => this.error = Some(format!("{err:#}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Hide the rows of the folder at `path`, or show them again.
    fn toggle(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.collapsed.remove(path) {
            self.collapsed.insert(path.to_owned());
        }
        cx.notify();
    }

    /// Lay the changes out as `layout`.
    fn lay_out(&mut self, layout: Layout, cx: &mut Context<Self>) {
        self.layout = layout;
        cx.notify();
    }

    /// The filter, and the switch between the list and the tree with the desktop's icons.
    fn toolbar(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let filter = Input::new(&self.filter).large().cleanable(true).prefix(Icon::new(IconName::Search).text_color(p.muted_foreground));
        let switch = ui::switch(
            [
                ui::switch_button("changes-as-list", IconName::List, self.layout == Layout::List, p, cx.listener(|this, _, _, cx| this.lay_out(Layout::List, cx))),
                ui::switch_button("changes-as-tree", IconName::ListTree, self.layout == Layout::Tree, p, cx.listener(|this, _, _, cx| this.lay_out(Layout::Tree, cx))),
            ],
            p,
        );
        h_flex().px(p.gutter).pb_2().gap_2().items_center().child(div().flex_1().min_w_0().child(filter)).child(switch)
    }

    /// The rows of `changes` the filter keeps, in the chosen layout, under
    /// why the last revert failed.
    fn rows(&self, changes: &Changes, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if changes.repository.is_none() {
            return vec![ui::note("The project isn't in git.", p.muted_foreground, p).into_any_element()];
        }
        if changes.changes.is_empty() {
            return vec![ui::note("No changes.", p.muted_foreground, p).into_any_element()];
        }
        let filter = self.filter.read(cx).value().trim().to_lowercase();
        let kept: Vec<(usize, &Change)> = changes.changes.iter().enumerate().filter(|(_, change)| change.relative_path.to_lowercase().contains(&filter)).collect();
        if kept.is_empty() {
            return vec![ui::note("No change matches the filter.", p.muted_foreground, p).into_any_element()];
        }
        let mut rows = Vec::new();
        match self.layout {
            Layout::List => {
                for (ix, change) in kept {
                    rows.push(self.file_row(ix, change, None, p, cx));
                }
            }
            Layout::Tree => self.tree_rows(&build_tree(kept), 0, &changes.changes, p, cx, &mut rows),
        }
        let error = self.error.clone().map(|why| ui::note(why, p.danger, p).into_any_element());
        error.into_iter().chain([ui::tree(rows, p).into_any_element()]).collect()
    }

    /// The rows of `nodes`, `depth` folders in, and of what is in those of
    /// their folders not collapsed, into `rows`.
    fn tree_rows(&self, nodes: &[Node], depth: usize, changes: &[Change], p: &Palette, cx: &mut Context<Self>, rows: &mut Vec<AnyElement>) {
        for node in nodes {
            match node {
                Node::Folder { path, label, children } => {
                    rows.push(self.folder_row(path, label, depth, changes, p, cx));
                    if !self.collapsed.contains(path) {
                        self.tree_rows(children, depth + 1, changes, p, cx, rows);
                    }
                }
                Node::File { ix, .. } => rows.push(self.file_row(*ix, &changes[*ix], Some(depth), p, cx)),
            }
        }
    }

    /// The row of the folder at `path`, saying `label`, `depth` folders in:
    /// tapped, its rows hide or show; long pressed, it offers to revert all
    /// of its `changes`.
    fn folder_row(&self, path: &str, label: &str, depth: usize, changes: &[Change], p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let expanded = !self.collapsed.contains(path);
        let inside: Vec<Change> = changes.iter().filter(|change| change.relative_path.starts_with(path)).cloned().collect();
        let toggled = path.to_owned();
        ui::tree_row(SharedString::from(format!("change-folder-{path}")), depth, p)
            .child(ui::disclosure(Some(expanded), p))
            .child(ui::folder_icon(expanded))
            .child(div().flex_1().min_w_0().truncate().child(label.to_owned()))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(&toggled, cx)))
            .test_support()
            .context_menu(self.revert_menu(label.to_owned(), inside, cx))
            .into_any_element()
    }

    /// The row of the `ix`th change: in the list (`depth` None) its folder
    /// beside its name, in the tree `depth` folders in. Tapped, its file
    /// opens; long pressed, it offers to revert it.
    fn file_row(&self, ix: usize, change: &Change, depth: Option<usize>, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let (folder, name) = change.relative_path.rsplit_once('/').unwrap_or(("", &change.relative_path));
        let deleted = change.kind == "deleted";
        let machine = self.machine.read(cx).profile().id.clone();
        let ask = Ask::File { machine, project: Some(self.project.clone()), path: change.path.clone() };
        let in_list = depth.is_none();
        ui::tree_row(SharedString::from(format!("change-{ix}")), depth.unwrap_or_default(), p)
            .when(!in_list, |row| row.child(ui::disclosure(None, p)))
            .child(Icon::new(IconName::File).flex_none().text_color(p.muted_foreground))
            .child(div().when(!in_list, |d| d.flex_1()).min_w_0().truncate().when(deleted, |d| d.line_through().text_color(p.muted_foreground)).child(name.to_owned()))
            .when(in_list, |row| row.child(ui::detail(folder.to_owned(), p.muted_foreground).flex_1().min_w_0().truncate()))
            .child(ui::detail(kind_letter(&change.kind), kind_color(&change.kind)).flex_none())
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(ask.clone())))
            .test_support()
            .context_menu(self.revert_menu(name.to_owned(), vec![change.clone()], cx))
            .into_any_element()
    }

    /// The menu a long press opens on a row: Revert, of the `picked` changes,
    /// of what `name` names.
    fn revert_menu(&self, name: String, picked: Vec<Change>, cx: &mut Context<Self>) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        let view = cx.entity().downgrade();
        move |menu, _, _| {
            let (view, name, picked) = (view.clone(), name.clone(), picked.clone());
            menu.item(PopupMenuItem::new("Revert").danger().on_click(move |_, window: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |this, cx| this.confirm_revert(&name, &picked, window, cx));
            }))
        }
    }
}

/// The folders and files of the changes `kept`, each with where it is in
/// the changes; a chain of folders of one child each is one row
/// ("src/Api/Controllers"), as the desktop's `build_tree` makes them.
fn build_tree<'a>(kept: impl IntoIterator<Item = (usize, &'a Change)>) -> Vec<Node> {
    #[derive(Default)]
    struct Dir {
        dirs: BTreeMap<String, Dir>,
        files: Vec<(String, usize)>,
    }
    let mut top = Dir::default();
    for (ix, change) in kept {
        let mut parts: Vec<&str> = change.relative_path.split('/').collect();
        let name = parts.pop().unwrap_or_default().to_owned();
        let mut dir = &mut top;
        for part in parts {
            dir = dir.dirs.entry(part.to_owned()).or_default();
        }
        dir.files.push((name, ix));
    }
    fn nodes(dir: Dir, prefix: &str) -> Vec<Node> {
        let mut out = Vec::new();
        for (name, mut sub) in dir.dirs {
            let mut label = name;
            while sub.files.is_empty() && sub.dirs.len() == 1 {
                let (next, inner) = sub.dirs.into_iter().next().unwrap_or_default();
                label = format!("{label}/{next}");
                sub = inner;
            }
            let path = format!("{prefix}{label}/");
            let children = nodes(sub, &path);
            out.push(Node::Folder { path, label, children });
        }
        out.extend(dir.files.into_iter().map(|(name, ix)| Node::File { ix, name }));
        out
    }
    nodes(top, "")
}

/// The letter the desktop's Changes panel shows for a change of `kind`.
fn kind_letter(kind: &str) -> &'static str {
    match kind {
        "added" => "A",
        "deleted" => "D",
        "renamed" => "R",
        "untracked" => "U",
        "conflicted" => "!",
        _ => "M",
    }
}

/// The color of the letter of a change of `kind`, the desktop's.
fn kind_color(kind: &str) -> Hsla {
    rgb(match kind {
        "added" | "untracked" => ADDED,
        "deleted" => DELETED,
        "renamed" => RENAMED,
        "conflicted" => CONFLICTED,
        _ => MODIFIED,
    })
    .into()
}

impl Render for ChangesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let shown = match &self.shown {
            Shown::Loading => vec![ui::note("Loading…", p.muted_foreground, &p).into_any_element()],
            Shown::Changes(changes) => self.rows(changes, &p, cx),
            Shown::Failed(why) => vec![ui::note(why.clone(), p.danger, &p).into_any_element()],
        };
        let refresh = ui::header_button("refresh-changes", IconName::RefreshCw, &p).on_click(cx.listener(|this, _, _, cx| this.load(cx)));
        let header = ui::header(Some(ui::back(cx)), format!("{} · Changes", self.project.name), Some(refresh.into_any_element()), &p);
        ui::screen("changes", v_flex().child(header).child(self.toolbar(&p, cx)), ui::page().children(shown))
    }
}

#[cfg(test)]
mod tests {
    use super::{Node, build_tree};
    use crate::tools::Change;

    #[test]
    fn a_chain_of_single_folders_is_one_row_and_folders_come_first() {
        let change = |path: &str| Change { path: format!("/repo/{path}"), relative_path: path.to_owned(), kind: "modified".to_owned() };
        let changes = [change("README.md"), change("src/Api/Controllers/A.cs"), change("src/Api/Controllers/B.cs")];
        let tree = build_tree(changes.iter().enumerate());
        let file = |ix: usize, name: &str| Node::File { ix, name: name.to_owned() };
        let folder = Node::Folder { path: "src/Api/Controllers/".to_owned(), label: "src/Api/Controllers".to_owned(), children: vec![file(1, "A.cs"), file(2, "B.cs")] };
        assert_eq!(tree, vec![folder, file(0, "README.md")]);
    }
}
