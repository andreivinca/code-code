//! A project's Changes tab: the files changed in git, opening in the
//! diff or image viewer. Only the selected patch is requested.
//! As the desktop's Changes panel shows them: in a list or a tree of their
//! folders, each with the letter of its change, a long press reverting a
//! file or all of a folder's; and here filtered by a part of their paths. A
//! folder's revert takes only the files the filter shows; the confirmation
//! says how many and which, and the revert goes only through the connection
//! the changes were read through, with the machine's versions of them as they
//! were shown: the machine refuses it when one changed since. A menu ([`since`])
//! chooses a comparison in their place, whose changes can't be reverted.

mod since;

use std::collections::HashSet;
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;

use agent_chat_ui::store::ThreadState;
use code_code_chat::changes::Since;
use code_code_core::document;
use code_code_core::git::{ChangeKind, ChangeNode, change_tree};
use code_code_remote_client::Session;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use code_code_touch_kit::{ContextSheetExt as _, SheetHeader, open_menu};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::component::{Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, Hsla, InteractiveElement as _, IntoElement, ListAlignment, ListHorizontalSizingBehavior, ListSizingBehavior, ListState,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task, TestSupportExt as _, UniformListScrollHandle, Window, div, list, px, rgb, uniform_list,
};
use gpui_material_symbols::Symbol;

use crate::machine::Machine;
use crate::phone::colors::Palette;
use crate::phone::{Ask, ui};
use crate::tools::{self, Target, Change, Changes, Reviewed};

/// The desktop's colors of the kinds of change (`code-code-gui`'s `theme`).
const MODIFIED: u32 = 0xe2c08d;
const ADDED: u32 = 0x73c991;
const DELETED: u32 = 0xc74e39;
const RENAMED: u32 = 0x6fa8dc;
const CONFLICTED: u32 = 0xe51400;

/// The most paths the confirmation of a revert names in its sentence; it
/// counts the others, and lists them all under it.
const NAMED_PATHS: usize = 5;

/// The height of the list of all a revert does, under its confirmation.
const EFFECTS_HEIGHT: f32 = 160.;

/// How far past the edges of that list its lines are drawn ahead.
const EFFECTS_OVERDRAW: f32 = 80.;

/// The project's changes.
pub(super) struct ChangesView {
    machine: Entity<Machine>,
    target: Target,
    /// The thread shown, whose turns can be compared.
    thread: Option<Entity<ThreadState>>,
    since: Since,
    /// The repository's folder there, once the machine said it.
    root: Option<String>,
    shown: Shown,
    /// The connection the changes shown were read through, which a revert goes through.
    /// None for those of a comparison.
    seen: Option<Session>,
    /// What the paths of the changes shown hold.
    filter: Entity<InputState>,
    layout: Layout,
    /// The folders of the tree whose rows are hidden, by their paths ("src/Api/").
    collapsed: HashSet<String>,
    /// The rows of the changes shown, until what they are made from changes.
    rows: Option<Rows>,
    scroll: UniformListScrollHandle,
    /// Why the last revert failed.
    error: Option<String>,
    /// The read of the changes on its way; a new one replaces it.
    loading: Option<Task<()>>,
    /// The revert on its way, while no other may start.
    reverting: Option<Task<()>>,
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

/// What a long press offers to revert, found among the changes when the
/// user picks it: a file, or what the filter shows of a folder of the tree.
#[derive(Clone)]
enum Picked {
    /// The file at this path in the repository.
    File(String),
    /// The folder at this path in the repository ("src/Api/").
    Folder(String),
}

/// The rows the filter, the layout and the collapsed folders leave of the
/// changes, of which only those on the screen are drawn.
struct Rows {
    rows: Vec<Row>,
    /// The row that needs the most room, whose width all of them scroll by.
    widest: Option<usize>,
    /// How many changes the filter keeps, in collapsed folders too.
    kept: usize,
}

/// A row of the changes.
enum Row {
    /// The folder of the tree at `path`, saying `label`, `depth` folders in.
    Folder { path: String, label: String, depth: usize },
    /// The `ix`th change, `depth` folders in; in the list when None.
    File { ix: usize, depth: Option<usize> },
}

impl EventEmitter<Ask> for ChangesView {}

impl ChangesView {
    pub(super) fn new(machine: Entity<Machine>, target: Target, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter changes"));
        let filtered = cx.subscribe(&filter, |this, _, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                this.lay_out_again(cx);
            }
        });
        Self {
            machine,
            target,
            thread: None,
            since: Since::Commit,
            root: None,
            shown: Shown::Loading,
            seen: None,
            filter,
            layout: Layout::Tree,
            collapsed: HashSet::new(),
            rows: None,
            scroll: UniformListScrollHandle::new(),
            error: None,
            loading: None,
            reverting: None,
            _filter: filtered,
        }
    }

    /// Show the changes as they are now, beside `thread`; those since the last commit
    /// when another thread was shown before.
    pub(super) fn show(&mut self, thread: Option<Entity<ThreadState>>, cx: &mut Context<Self>) {
        if self.thread != thread {
            self.thread = thread;
            self.choose(Since::Commit, cx);
        }
        self.load(cx);
    }

    /// Ask the machine for the changes again; while a revert runs, the
    /// changes it answers with are those read, as a read meanwhile could
    /// answer with the changes from before it.
    pub(super) fn load(&mut self, cx: &mut Context<Self>) {
        if self.reverting.is_some() {
            return;
        }
        self.error = None;
        cx.notify();
        if let Some(changes) = self.recorded_changes(cx) {
            self.loading = None;
            self.shown = Shown::Changes(changes);
            self.lay_out_again(cx);
            return;
        }
        let comparison = self.since.comparison(self.turns(cx));
        if self.since != Since::Commit && comparison.is_none() {
            self.loading = None;
            self.shown = Shown::Failed("Turn data unavailable.".into());
            return;
        }
        let target = self.target.clone();
        let loading = self.machine.read(cx).with_session(move |session| async move {
            match comparison {
                Some(comparison) => Ok((tools::compared_changes(session, target, comparison).await?, None)),
                None => Ok((tools::git_changes(session.clone(), target).await?, Some(session))),
            }
        });
        self.loading = Some(cx.spawn(async move |this, cx| {
            let loaded = loading.await;
            let _ = this.update(cx, |this, cx| {
                match loaded {
                    Ok((changes, session)) => {
                        this.root = changes.repository.clone();
                        this.shown = Shown::Changes(changes);
                        this.seen = session;
                    }
                    Err(err) => this.shown = Shown::Failed(format!("{err:#}")),
                }
                this.lay_out_again(cx);
            });
        }));
    }

    /// The changes the filter keeps, each with where it is in `changes`.
    fn kept<'a>(&self, changes: &'a Changes, cx: &Context<Self>) -> Vec<(usize, &'a Change)> {
        let filter = self.filter.read(cx).value().trim().to_lowercase();
        changes.changes.iter().enumerate().filter(|(_, change)| change.relative_path.to_lowercase().contains(&filter)).collect()
    }

    /// Ask before reverting what `picked` names, which `name` names to the
    /// user, as the desktop asks; then revert it, through the connection the
    /// changes shown were read through, with their versions as shown. What
    /// the question names is what is reverted, whatever is read meanwhile.
    fn confirm_revert(&mut self, name: &str, picked: &Picked, window: &mut Window, cx: &mut Context<Self>) {
        let (Shown::Changes(changes), Some(seen), None) = (&self.shown, self.seen.clone(), &self.reverting) else {
            return;
        };
        let targets: Vec<Change> = self.kept(changes, cx).into_iter().map(|(_, change)| change).filter(|change| picked.holds(change)).cloned().collect();
        if targets.is_empty() {
            return;
        }
        let reviewed = match reviewed(&targets) {
            Ok(reviewed) => reviewed,
            Err(why) => {
                self.error = Some(why);
                cx.notify();
                return;
            }
        };
        let title = SharedString::from(format!("Revert the changes to {name}?"));
        let detail = SharedString::from(revert_detail(&targets));
        let listed = targets.len() > NAMED_PATHS;
        let effects: Rc<[SharedString]> = targets.iter().map(|change| SharedString::from(effect(change))).collect();
        let effects_shown = ListState::new(effects.len(), ListAlignment::Top, px(EFFECTS_OVERDRAW));
        let view = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (view, reviewed, seen) = (view.clone(), reviewed.clone(), seen.clone());
            let description = v_flex().gap_2().child(detail.clone()).when(listed, |d| {
                let effects = effects.clone();
                d.child(list(effects_shown.clone(), move |ix, _, _| div().child(effects[ix].clone()).into_any_element()).h(px(EFFECTS_HEIGHT)))
            });
            alert.title(title.clone()).description(description).show_cancel(true).ok_text("Revert").ok_variant(ButtonVariant::Danger).on_ok(move |_, _, cx| {
                let _ = view.update(cx, |this, cx| this.revert(reviewed.clone(), &seen, cx));
                true
            })
        });
    }

    /// Revert the `reviewed` changes through `seen`, the connection they were
    /// read through; the changes left are shown. A read on its way is dropped:
    /// it could show the changes from before. When the revert fails, the
    /// changes are read again, under why it failed.
    fn revert(&mut self, reviewed: Vec<Reviewed>, seen: &Session, cx: &mut Context<Self>) {
        if self.reverting.is_some() {
            return;
        }
        let target = self.target.clone();
        let reverting = self.machine.read(cx).change(seen, move |session| tools::revert_git_changes(session, target, reviewed));
        self.error = None;
        self.loading = None;
        self.reverting = Some(cx.spawn(async move |this, cx| {
            let reverted = reverting.await;
            let _ = this.update(cx, |this, cx| {
                this.reverting = None;
                match reverted {
                    Ok(changes) => this.shown = Shown::Changes(changes),
                    Err(err) => {
                        this.load(cx);
                        this.error = Some(format!("{err:#}"));
                    }
                }
                this.lay_out_again(cx);
            });
        }));
        cx.notify();
    }

    /// Hide the rows of the folder at `path`, or show them again.
    fn toggle(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.collapsed.remove(path) {
            self.collapsed.insert(path.to_owned());
        }
        self.lay_out_again(cx);
    }

    /// Make the rows again when they are next drawn, as what they are made
    /// from changed.
    fn lay_out_again(&mut self, cx: &mut Context<Self>) {
        self.rows = None;
        cx.notify();
    }

    /// The filter and a required choice of list or tree layout.
    /// Since when the changes are shown is chosen beside the layout.
    fn toolbar(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let filter = Input::new(&self.filter).large().cleanable(true).prefix(Icon::new(IconName::Search).text_color(p.muted_foreground));
        let switch = ui::icon_segments(
            "changes-layout",
            "Changes layout",
            self.layout,
            [
                (Layout::List, "changes-as-list", Symbol::LIST, "List"),
                (Layout::Tree, "changes-as-tree", Symbol::ACCOUNT_TREE, "Tree"),
            ],
            cx.listener(|this, layout: &Layout, _, cx| {
                this.layout = *layout;
                this.lay_out_again(cx);
            }),
        );
        let choices = h_flex().gap_2().justify_between().child(self.since_button(p, cx)).child(switch);
        v_flex().px(p.gutter).pb_2().gap_2().child(choices).child(filter)
    }

    /// The rows of `changes` the filter keeps, in the chosen layout.
    fn lay_out(&self, changes: &Changes, window: &Window, cx: &Context<Self>) -> Rows {
        let kept = self.kept(changes, cx);
        let count = kept.len();
        let mut rows = Vec::new();
        match self.layout {
            Layout::List => rows.extend(kept.into_iter().map(|(ix, _)| Row::File { ix, depth: None })),
            Layout::Tree => self.tree_rows(change_tree(kept.into_iter().map(|(ix, change)| (ix, change.relative_path.as_str()))), 0, &mut rows),
        }
        let widest = ui::widest_tree_row(rows.iter().map(|row| row.texts(&changes.changes)), window);
        Rows { rows, widest, kept: count }
    }

    /// The rows of `nodes`, `depth` folders in, and of what is in those of
    /// their folders not collapsed, into `rows`.
    fn tree_rows(&self, nodes: Vec<ChangeNode>, depth: usize, rows: &mut Vec<Row>) {
        for node in nodes {
            match node {
                ChangeNode::Folder { path, label, children } => {
                    let expanded = !self.collapsed.contains(&path);
                    rows.push(Row::Folder { path, label, depth });
                    if expanded {
                        self.tree_rows(children, depth + 1, rows);
                    }
                }
                ChangeNode::File { ix, .. } => rows.push(Row::File { ix, depth: Some(depth) }),
            }
        }
    }

    /// The rows in `range`, those on the screen.
    fn draw_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (Shown::Changes(changes), Some(laid_out)) = (&self.shown, &self.rows) else {
            return Vec::new();
        };
        let p = Palette::of(cx);
        laid_out.rows[range]
            .iter()
            .map(|row| match row {
                Row::Folder { path, label, depth } => self.folder_row(path, label, *depth, &p, cx),
                Row::File { ix, depth } => self.file_row(*ix, &changes.changes[*ix], *depth, &p, cx),
            })
            .collect()
    }

    /// What the tab shows under its toolbar: the changes, or why there are none.
    fn body(&mut self, p: &Palette, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let note = |text: &str| ui::note(text.to_owned(), p.muted_foreground, p).into_any_element();
        let changes = match &self.shown {
            Shown::Loading => return note("Loading…"),
            Shown::Failed(why) => return ui::note(why.clone(), p.danger, p).into_any_element(),
            Shown::Changes(changes) if changes.repository.is_none() => return note("The project isn't in git."),
            Shown::Changes(changes) if changes.changes.is_empty() => return note("No changes."),
            Shown::Changes(changes) => changes,
        };
        let total = changes.changes.len();
        let laid_out = match self.rows.take() {
            Some(rows) => rows,
            None => self.lay_out(changes, window, cx),
        };
        let Rows { rows, widest, kept } = self.rows.insert(laid_out);
        if *kept == 0 {
            return note("No change matches the filter.");
        }
        let count = ui::section(count_title(*kept, total), p).id("changes-count").test_support();
        let mut rows = uniform_list("change-paths", rows.len(), cx.processor(|this, range, _, cx| this.draw_rows(range, cx)))
            .with_width_from_item(*widest)
            .with_sizing_behavior(ListSizingBehavior::Infer)
            .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
            .track_scroll(&self.scroll)
            .min_h_0();
        rows.style().restrict_scroll_to_axis = Some(true);
        let bar = Scrollbar::vertical(&self.scroll).mode(ScrollbarMode::Always);
        v_flex().min_h_0().child(count).child(ui::tree(rows, p).relative().min_h_0().child(bar)).into_any_element()
    }

    /// The row of the folder at `path`, saying `label`, `depth` folders in:
    /// tapped, its rows hide or show; long pressed, it offers to revert the
    /// changes in it that the filter shows.
    fn folder_row(&self, path: &str, label: &str, depth: usize, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let expanded = !self.collapsed.contains(path);
        let toggled = path.to_owned();
        ui::tree_row(SharedString::from(format!("change-folder-{path}")), depth, p)
            .w_full()
            .child(ui::disclosure(Some(expanded), p))
            .child(ui::folder_icon(expanded))
            .child(div().whitespace_nowrap().child(label.to_owned()))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(&toggled, cx)))
            .test_support()
            .when(self.is_revertible(), |row| row.context_sheet(self.revert_menu(label.to_owned(), Picked::Folder(path.to_owned()), cx)))
            .into_any_element()
    }

    /// The row of the `ix`th change: in the list (`depth` None) its folder
    /// beside its name, in the tree `depth` folders in. A tap opens its diff
    /// or the current picture. A long press offers to revert it.
    fn file_row(&self, ix: usize, change: &Change, depth: Option<usize>, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let (folder, name) = folder_and_name(change);
        let deleted = change.kind == ChangeKind::Deleted;
        let machine = self.machine.read(cx).id().to_owned();
        let ask = if change.range.is_none() && !deleted && document::is_image(Path::new(&change.path)) {
            Ask::File { machine, target: Some(self.target.clone()), path: change.path.clone() }
        } else {
            Ask::Diff { machine, target: self.target.clone(), path: change.path.clone(), range: change.range.clone() }
        };
        let in_list = depth.is_none();
        ui::tree_row(SharedString::from(format!("change-{ix}")), depth.unwrap_or_default(), p)
            .w_full()
            .when(!in_list, |row| row.child(ui::disclosure(None, p)))
            .child(Icon::new(IconName::File).flex_none().text_color(p.muted_foreground))
            .child(div().whitespace_nowrap().when(deleted, |d| d.line_through().text_color(p.muted_foreground)).child(name.to_owned()))
            .when(in_list, |row| row.child(ui::detail(folder.to_owned(), p.muted_foreground).whitespace_nowrap()))
            .child(ui::detail(change.kind.letter(), kind_color(change.kind)).ml_auto().flex_none())
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(ask.clone())))
            .test_support()
            .when(self.is_revertible(), |row| row.context_sheet(self.revert_menu(name.to_owned(), Picked::File(change.relative_path.clone()), cx)))
            .into_any_element()
    }

    /// Whether the changes shown are the working tree's, which can be reverted.
    fn is_revertible(&self) -> bool {
        self.since == Since::Commit
    }

    /// The menu a long press opens on a row: Revert, of what `picked` names,
    /// which `name` names to the user.
    fn revert_menu(&self, name: String, picked: Picked, cx: &mut Context<Self>) -> impl Fn(&mut Window, &mut App) + 'static {
        let view = cx.entity().downgrade();
        move |window, cx| {
            let (view, title, picked) = (view.clone(), name.clone(), picked.clone());
            let (kind, icon) = match picked {
                Picked::File(_) => ("File changes", IconName::File),
                Picked::Folder(_) => ("Folder changes", IconName::Folder),
            };
            let header = SheetHeader::new(kind, icon).subtitle(None, name.clone());
            let action = PopupMenuItem::new("Revert").icon(IconName::RotateCcw).danger().on_click(move |_, window, cx| {
                let _ = view.update(cx, |this, cx| this.confirm_revert(&title, &picked, window, cx));
            });
            open_menu(header, vec![action], |_| {}, window, cx);
        }
    }
}

impl Row {
    /// How many folders in it is, its name and what it says beside it.
    fn texts<'a>(&'a self, changes: &'a [Change]) -> (usize, &'a str, &'a str) {
        match self {
            Row::Folder { label, depth, .. } => (*depth, label, ""),
            Row::File { ix, depth } => {
                let (folder, name) = folder_and_name(&changes[*ix]);
                match depth {
                    Some(depth) => (*depth, name, ""),
                    None => (0, name, folder),
                }
            }
        }
    }
}

impl Picked {
    /// Whether `change` is what it names, or in it.
    fn holds(&self, change: &Change) -> bool {
        match self {
            Picked::File(path) => change.relative_path == *path,
            Picked::Folder(path) => change.relative_path.starts_with(path.as_str()),
        }
    }
}

/// The folder of `change` in the repository, empty at its top, and its name.
fn folder_and_name(change: &Change) -> (&str, &str) {
    change.relative_path.rsplit_once('/').unwrap_or(("", &change.relative_path))
}

/// `targets` as the machine is to revert them, each with the version it gave;
/// else why they can't be reverted from the phone.
fn reviewed(targets: &[Change]) -> Result<Vec<Reviewed>, String> {
    targets
        .iter()
        .map(|change| match (&change.revert_version, &change.revert_unavailable) {
            (Some(version), _) => Ok(Reviewed { relative_path: change.relative_path.clone(), revert_version: version.clone() }),
            (None, Some(why)) => Err(format!("{} can't be reverted from the phone: {why}. Nothing was reverted.", change.relative_path)),
            (None, None) => Err("The machine's code-code doesn't say which version of the changes it would revert: update it to revert from the phone. Nothing was reverted.".to_owned()),
        })
        .collect()
}

/// What reverting `change` does to its files.
fn effect(change: &Change) -> String {
    let rel = &change.relative_path;
    match (change.kind, &change.original_relative_path) {
        (ChangeKind::Renamed, Some(original)) => format!("restore {original} and remove {rel}"),
        (ChangeKind::Added | ChangeKind::Untracked | ChangeKind::Renamed, _) => format!("remove {rel}"),
        _ => format!("restore {rel}"),
    }
}

/// What the confirmation of reverting `targets` says: how many files, what
/// happens to which, and what is lost.
fn revert_detail(targets: &[Change]) -> String {
    let removes = targets.iter().any(|change| matches!(change.kind, ChangeKind::Added | ChangeKind::Untracked | ChangeKind::Renamed));
    let lost = match removes {
        true => "Their changes are lost; removed files are deleted permanently.",
        false => "Their changes are lost: the files go back to their last commit.",
    };
    let count = match targets.len() {
        1 => "1 file".to_owned(),
        count => format!("{count} files"),
    };
    let mut named = targets.iter().take(NAMED_PATHS).map(effect).collect::<Vec<_>>().join(", ");
    let more = targets.len().saturating_sub(NAMED_PATHS);
    if more > 0 {
        named.push_str(&format!(" and {more} more, all listed below"));
    }
    format!("{count}: {named}. {lost}")
}

/// How many files changed, over their list; while the filter hides some,
/// how many of them it shows.
fn count_title(kept: usize, total: usize) -> String {
    let files = if total == 1 {
        "file"
    } else {
        "files"
    };
    if kept == total {
        format!("{total} changed {files}")
    } else {
        format!("{kept} of {total} changed {files}")
    }
}

/// The color of the letter of a change of `kind`, the desktop's.
fn kind_color(kind: ChangeKind) -> Hsla {
    rgb(match kind {
        ChangeKind::Modified => MODIFIED,
        ChangeKind::Added | ChangeKind::Untracked => ADDED,
        ChangeKind::Deleted => DELETED,
        ChangeKind::Renamed => RENAMED,
        ChangeKind::Conflicted => CONFLICTED,
    })
    .into()
}

impl Render for ChangesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let reverting = self.reverting.is_some().then(|| ui::note("Reverting…", p.muted_foreground, &p));
        let error = self.error.clone().map(|why| ui::note(why, p.danger, &p).id("changes-error").test_support());
        let refresh = ui::header_button("refresh-changes", IconName::RefreshCw, "Refresh", &p).on_click(cx.listener(|this, _, _, cx| this.load(cx)));
        let header = ui::header(Some(ui::back(cx)), format!("{} · Changes", self.target.project.name), Some(refresh.into_any_element()), &p);
        let body = ui::page().flex_1().min_h_0().children(reverting).children(error).child(self.body(&p, window, cx));
        v_flex().size_full().child(header).child(self.toolbar(&p, cx)).child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::{ChangeKind, NAMED_PATHS, count_title, revert_detail, reviewed};
    use crate::tools::Change;

    fn change(path: &str, kind: &str) -> Change {
        Change { path: format!("/repo/{path}"), relative_path: path.to_owned(), original_relative_path: None, kind: ChangeKind::named(kind).unwrap(), revert_version: Some(format!("v1:{path}")), revert_unavailable: None, range: None }
    }

    #[test]
    fn the_confirmation_of_a_revert_counts_and_names_what_it_reverts() {
        assert_eq!(revert_detail(&[change("src/a.rs", "modified")]), "1 file: restore src/a.rs. Their changes are lost: the files go back to their last commit.");
        let many: Vec<Change> = (0..NAMED_PATHS + 2).map(|ix| change(&format!("f{ix}"), if ix == 0 {
            "untracked"
        } else {
            "modified"
        })).collect();
        assert_eq!(
            revert_detail(&many),
            "7 files: remove f0, restore f1, restore f2, restore f3, restore f4 and 2 more, all listed below. Their changes are lost; removed files are deleted permanently."
        );
    }

    #[test]
    fn the_confirmation_of_a_rename_names_both_its_paths() {
        let moved = Change { original_relative_path: Some("src/old.txt".to_owned()), ..change("src/moved.txt", "renamed") };
        assert_eq!(revert_detail(&[moved]), "1 file: restore src/old.txt and remove src/moved.txt. Their changes are lost; removed files are deleted permanently.");
    }

    #[test]
    fn a_change_without_a_version_is_not_reverted_from_the_phone() {
        let unversioned = Change { revert_version: None, ..change("b.rs", "modified") };
        assert!(reviewed(&[change("a.rs", "modified"), unversioned]).is_err());
        let refused = Change { revert_version: None, revert_unavailable: Some("b.rs can't be read".to_owned()), ..change("b.rs", "modified") };
        assert!(reviewed(&[refused]).unwrap_err().contains("can't be read"));
    }

    #[test]
    fn the_count_says_how_many_files_changed_and_how_many_the_filter_shows() {
        assert_eq!(count_title(1, 1), "1 changed file");
        assert_eq!(count_title(12, 12), "12 changed files");
        assert_eq!(count_title(3, 12), "3 of 12 changed files");
    }
}
