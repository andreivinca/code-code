//! The rows of the Projects panel's projects: a tile of the project's kind, its name over
//! its git branch and the dots of its chat's threads (as the chat's header shows them),
//! and at its end what it is doing (running, building) and whether it has unsaved files.
//! Unless folded, a row of each of its chat's threads at work follows it, in place of the
//! dots, which shows the project with that thread; one another of them started is on a
//! branch under it.

use std::path::PathBuf;
use std::rc::Rc;

use agent_chat_ui::active::{ActiveDot, DOT_SIZE, dot as thread_dot, shown_dots};
use agent_chat_ui::chat::{Family, families};
use agent_chat_ui::store::request_in;
use agent_chat_ui::theme::Palette;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::super::{ProjectThreads, Shell, ThreadOwner};
use super::keys::Choice;
use super::tree::Tree;
use code_code_core::ide::ProjectRef;
use code_code_core::plugin::FOLDER_KIND;
use code_code_core::workspace::RunState;
use code_code_touch_kit::{BRANCH_LINE, Branch, tree as branches_of};
use loft_protocol::{Request, Response, ThreadId};

use crate::theme;
use crate::ui::{buttons, icons, menus, sliding};

/// The height of a project's row.
pub(super) const HEIGHT: Pixels = px(40.);
/// The height of the row of a thread at work under its project's row.
const THREAD_HEIGHT: Pixels = px(26.);
/// Space between thread rows and around the expanded list.
const THREAD_GAP: Pixels = px(3.);
/// The space between a thread's dot and the line to the threads it started.
const DOT_CLEARANCE: Pixels = px(4.);
/// The bar at the start of the row of the thread a project shows, which has no fill, so that
/// it doesn't read as a second project.
const SELECTED_BAR: Size<Pixels> = size(px(3.), px(16.));
/// The space before that bar.
const SELECTED_BAR_INSET: Pixels = px(2.);
/// The group of a project's row, whose buttons show while the pointer is over it.
const ROW_GROUP: &str = "project-row";
const THREAD_GROUP: &str = "project-thread-row";
/// The width and height of the tile a project's row starts with.
pub(super) const TILE_SIZE: Pixels = px(26.);
/// The size of the icon in a row's tile, and of a machine's icon: whole pixels that leave
/// the same whole margin on each side of it, so it sits in the middle at any scale.
pub(super) const TILE_ICON_SIZE: Pixels = px(14.);
/// The space before a row's tile, and before a machine's icon, which lines up with it.
pub(super) const INSET: Pixels = px(10.);
/// The space between a row's tile and its name.
pub(super) const GAP: Pixels = px(10.);
/// The room for a thread's dot and around it: in line with the projects' tiles, or close to
/// the branch it is on.
#[derive(Clone, Copy)]
struct DotRoom {
    before: Pixels,
    width: Pixels,
    after: Pixels,
}

const UNDER_TILE: DotRoom = DotRoom { before: INSET, width: TILE_SIZE, after: GAP };
const ON_BRANCH: DotRoom = DotRoom { before: px(8.), width: px(DOT_SIZE), after: px(8.) };

/// The line height of a project's name and the line under it, a little tighter than the text's.
const NAME_LINES_HEIGHT: f32 = 1.5;

/// A list of projects whose rows are reordered by dragging: the projects of one machine
/// (`None` for this one).
#[derive(Clone, PartialEq)]
pub(super) struct ProjectList(pub(super) Option<String>);

/// A project of the list, as its row shows it.
pub(super) struct Row {
    /// Its index in the engine's list.
    pub(super) ix: usize,
    pub(super) name: SharedString,
    /// The git branch of its folder; empty when it has none.
    pub(super) branch: SharedString,
    /// The kind of project: a plugin's, or a folder.
    pub(super) kind: String,
    pub(super) path: PathBuf,
    pub(super) active: bool,
    pub(super) run_state: Option<RunState>,
    pub(super) dirty: bool,
    /// The machine the project runs on; `None` for this one.
    pub(super) machine: Option<String>,
    /// The dots of its chat's threads: those active, then the others at work.
    pub(super) threads: Vec<ActiveDot>,
    /// Whether its threads' rows are folded under it, their dots shown instead.
    pub(super) collapsed: bool,
    /// The thread it shows with its workspace, while it is the project shown.
    pub(super) selected: Option<ThreadId>,
    /// The project, as its chat names it.
    pub(super) owner: ProjectRef,
    /// Whether it was made from a form, which edits it.
    pub(super) editable: bool,
}

/// The rounded square a project's row starts with: `icon` in the color of the project's
/// kind on a tint of it; for the project shown, filled with that color.
/// The project's `number` takes the icon's place while it shows.
fn tile(icon: Icon, number: Option<usize>, color: Hsla, active: bool, background: Hsla) -> Div {
    let (fill, ink) = match active {
        true => (color, background),
        false => (color.opacity(0.16), color),
    };
    let mark = match number {
        Some(number) => div().text_sm().font_weight(FontWeight::BOLD).text_color(ink).child(number.to_string()).into_any_element(),
        None => icon.with_size(TILE_ICON_SIZE).text_color(ink).into_any_element(),
    };
    div().relative().size(TILE_SIZE).flex_none().flex().items_center().justify_center().rounded(px(7.)).bg(fill).child(mark)
}

/// Ask only when the tooltip opens, using the hovered thread's machine and checkout.
fn thread_tooltip(threads: &Entity<ProjectThreads>, owner: &ProjectRef, thread: &ActiveDot) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let (threads, machine) = (threads.clone(), owner.machine.clone());
    let (id, revision) = (thread.id.clone(), thread.workspace_revision);
    let title: SharedString = match thread.state.word() {
        Some(word) => format!("{} · {word}", thread.title).into(),
        None => thread.title.clone().into(),
    };
    move |window, cx| {
        let store = threads.read(cx).store(&machine).cloned();
        let details = cx.new(|cx| {
            if let Some(store) = store {
                let id = id.clone();
                let request = Request::CountThreadChanges { thread_ids: vec![id.clone()] };
                let source = store.downgrade();
                request_in(&store, request, cx, move |tip: &mut ThreadTip, result, cx| {
                    let Ok(Response::ThreadChanges { changed_files, branches }) = result else {
                        return;
                    };
                    let Some(store) = source.upgrade() else {
                        return;
                    };
                    if !store.read(cx).workspace.threads.iter().any(|t| t.id == id && t.workspace_revision == revision) {
                        return;
                    }
                    let Some(count) = changed_files.get(&id) else {
                        return;
                    };
                    let files = match count {
                        1 => "1 file changed".to_owned(),
                        _ => format!("{count} files changed"),
                    };
                    tip.git = Some(match branches.get(&id) {
                        Some(branch) => format!("{branch} · {files}").into(),
                        None => files.into(),
                    });
                    cx.notify();
                });
            }
            ThreadTip { title: title.clone(), git: None }
        });
        Tooltip::element(move |_, _| details.clone()).build(window, cx)
    }
}

struct ThreadTip {
    title: SharedString,
    git: Option<SharedString>,
}

impl Render for ThreadTip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex().max_w(px(420.)).py_1().gap_1()
            .child(self.title.clone())
            .when_some(self.git.clone(), |tip, git| {
                tip.child(div().id("thread-tooltip-git").aria_label(git.clone()).text_xs().text_color(cx.theme().muted_foreground).child(git).test_support())
            })
    }
}

/// The dots of the threads of row `ix`'s chat, as many as the chat's header shows, the
/// idle ones left out first and the others counted after them. Hovering one names its
/// thread; clicking it opens the thread in the project's chat.
fn thread_dots(ix: usize, owner: &ProjectRef, threads: Vec<ActiveDot>, tree: &Tree<'_>, cx: &App) -> Div {
    let palette = Palette::of(cx);
    let states: Vec<_> = threads.iter().map(|thread| thread.state).collect();
    let shown = shown_dots(&states);
    let hidden = threads.len() - shown.len();
    let dots = threads.into_iter().enumerate().filter(|(at, _)| shown.contains(at)).map(|(_, thread)| {
        let tooltip = thread_tooltip(tree.threads, owner, &thread);
        let (shell, owner) = (tree.shell.clone(), owner.clone());
        let id = thread.id.0.clone();
        div()
            .id(SharedString::from(format!("thread-dot-{ix}-{id}")))
            .p(px(2.))
            .cursor_pointer()
            .child(thread_dot(thread.state, &palette))
            .tooltip(tooltip)
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                let _ = shell.update(cx, |shell, cx| shell.show_chat_thread(&owner, id.clone(), cx));
            })
            .test_support()
    });
    h_flex()
        .gap(px(2.))
        .ml(px(-2.))
        .children(dots)
        .when(hidden > 0, |row| row.child(div().pl_1().text_xs().text_color(cx.theme().muted_foreground).child(format!("+{hidden}"))))
}

/// The git `branch` of the project at `ix`, under its name.
fn branch_label(ix: usize, branch: SharedString, cx: &App) -> impl IntoElement {
    h_flex()
        .id(("project-branch", ix))
        .aria_label(branch.clone())
        .min_w_0()
        .gap_1()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(Icon::new(AssetIcon::GitBranch).xsmall().flex_none())
        .child(div().min_w_0().truncate().child(branch))
        .test_support()
}

/// The row of a thread, as [`thread_row`] draws it, over those of the threads its agent
/// started, on branches under its dot.
fn thread_family(ix: usize, owner: &ProjectRef, family: Family<ActiveDot>, room: DotRoom, selected: Option<&ThreadId>, tree: &Tree<'_>, cx: &App) -> AnyElement {
    let Family { row, children } = family;
    let is_selected = selected == Some(&row.id);
    let row = thread_row(ix, owner, row, room, is_selected, tree, cx);
    if children.is_empty() {
        return row;
    }
    let branches = children.into_iter().map(|child| Branch { content: thread_family(ix, owner, child, ON_BRANCH, selected, tree, cx), row_height: THREAD_HEIGHT }).collect();
    let rise = (THREAD_HEIGHT - px(DOT_SIZE)) / 2. - DOT_CLEARANCE;
    let under = branches_of(branches, rise, cx.theme().sidebar, cx.theme().muted_foreground);
    v_flex().child(row).child(under.ml(room.before + (room.width - BRANCH_LINE) / 2.)).into_any_element()
}

/// The row of `thread`, one of the threads at work of the project `owner` at `ix`, under the
/// project's row: its dot, in its `room`, and its title, bold after a bar while the project shows it.
/// Clicking the row opens the thread. Its close button appears on hover.
fn thread_row(ix: usize, owner: &ProjectRef, thread: ActiveDot, room: DotRoom, selected: bool, tree: &Tree<'_>, cx: &App) -> AnyElement {
    let palette = Palette::of(cx);
    let theme = cx.theme();
    let hover = theme.list_hover;
    let bar = selected.then(|| {
        let top = (THREAD_HEIGHT - SELECTED_BAR.height) / 2.;
        div().absolute().left(SELECTED_BAR_INSET).top(top).w(SELECTED_BAR.width).h(SELECTED_BAR.height).rounded_full().bg(rgb(theme::ACCENT))
    });
    let tooltip = thread_tooltip(tree.threads, owner, &thread);
    let (threads, close_owner) = (tree.threads.clone(), owner.clone());
    let close_id = thread.id;
    let id = close_id.0.clone();
    let chosen = tree.is_chosen(&Choice::Thread(ix, close_id.clone()));
    let close = buttons::ghost_button(Button::new(SharedString::from(format!("thread-close-{ix}-{id}"))), cx)
        .xsmall().icon(IconName::Close).tooltip("Close thread")
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            threads.update(cx, |threads, cx| threads.close(&ThreadOwner::Project(close_owner.clone()), &close_id, window, cx));
        });
    let (shell, owner) = (tree.shell.clone(), owner.clone());
    h_flex()
        .id(SharedString::from(format!("thread-row-{ix}-{id}")))
        .group(THREAD_GROUP)
        .aria_selected(selected)
        .relative()
        .tooltip(tooltip)
        .h(THREAD_HEIGHT)
        .flex_none()
        .pl(room.before)
        .pr_1()
        .rounded(px(6.))
        .cursor_pointer()
        .text_sm()
        .map(|el| match chosen {
            true => el.bg(hover),
            false => el.hover(|s| s.bg(hover)),
        })
        .when(selected, |el| el.font_weight(FontWeight::SEMIBOLD).text_color(rgb(theme::BRIGHT)))
        .children(bar)
        .child(h_flex().w(room.width).mr(room.after).flex_none().justify_center().child(thread_dot(thread.state, &palette)))
        .child(div().flex_1().min_w_0().mr_1().truncate().child(thread.title))
        .child(div().flex_none().invisible().group_hover(THREAD_GROUP, |s| s.visible()).child(close))
        .on_click(move |_, _, cx| {
            let _ = shell.update(cx, |shell, cx| shell.show_chat_thread(&owner, id.clone(), cx));
        })
        .test_support()
        .into_any_element()
}

/// What the end of the row of the project at `ix` holds for its chat's threads: a
/// button that starts a new one, shown while the pointer is over the row, and, with
/// `threads` at work, one that folds their rows under it or unfolds them.
fn thread_buttons(ix: usize, owner: &ProjectRef, threads: bool, collapsed: bool, shell: &WeakEntity<Shell>, cx: &App) -> Div {
    let (s_new, s_fold, owner) = (shell.clone(), shell.clone(), owner.clone());
    let new_thread = buttons::icon_button(("project-new-thread", ix), IconName::Plus, "New thread", cx).on_click(move |_, _, cx| {
        cx.stop_propagation();
        let _ = s_new.update(cx, |shell, cx| shell.new_chat_thread(&owner, cx));
    });
    let fold = threads.then(|| {
        let (icon, says) = match collapsed {
            true => (IconName::ChevronRight, "Show its threads"),
            false => (IconName::ChevronDown, "Hide its threads"),
        };
        buttons::icon_button(("project-threads-fold", ix), icon, says, cx).on_click(move |_, _, cx| {
            cx.stop_propagation();
            if let Some(shell) = s_fold.upgrade() {
                shell.read(cx).ide().update(|ide| ide.toggle_thread_rows(ix));
            }
        })
    });
    h_flex().flex_none().child(div().invisible().group_hover(ROW_GROUP, |s| s.visible()).child(new_thread)).children(fold)
}

/// A short word at a row's end, in `color` on a tint of it, after `mark`.
fn pill(mark: AnyElement, label: &'static str, color: Hsla) -> Div {
    h_flex().flex_none().gap_1().h(px(18.)).px(px(6.)).rounded_full().bg(color.opacity(0.14)).text_color(color).text_sm().child(mark).child(label)
}

/// A dot in `color`, the mark of a [`pill`].
fn dot(color: Hsla) -> AnyElement {
    div().size(px(6.)).flex_none().rounded_full().bg(color).into_any_element()
}

/// What `row` shows at its end of what its project is doing: its program running or
/// building.
fn activity(row: &Row) -> Option<Div> {
    let running: Hsla = rgb(theme::RUNNING).into();
    let building: Hsla = rgb(theme::BUSY).into();
    match row.run_state {
        Some(RunState::Running) => Some(pill(Icon::new(IconName::Play).xsmall().text_color(running).into_any_element(), "Running", running)),
        Some(RunState::Building) => Some(pill(dot(building), "Building", building)),
        _ => None,
    }
}

/// The row of a project at `position` of `list`, whose rows show the projects at `order`
/// of the engine's list: the tile of its kind, its name over its branch and its chat's dots,
/// what it is doing, and a dot while it has unsaved files. A right click edits one made from a form, and
/// removes it. Dragged, it slides up and down its list.
/// Its tile shows `number` instead of its kind while Alt picks a project by its number.
pub(super) fn project_row(mut row: Row, position: usize, number: Option<usize>, list: &ProjectList, order: &Rc<[usize]>, tree: &Tree<'_>, cx: &App) -> AnyElement {
    let shell = tree.shell;
    let theme = cx.theme();
    let (fg, muted, hover, active_bg) = (theme.foreground, theme.muted_foreground, theme.list_hover, theme.list_active);
    let ix = row.ix;
    let (s_click, s_menu, s_move) = (shell.clone(), shell.clone(), shell.clone());
    let order = order.clone();
    let move_row = move |from: usize, to: usize, _: &mut Window, cx: &mut App| {
        if let Some(shell) = s_move.upgrade() {
            shell.read(cx).ide().update(|ide| ide.move_project(order[from], order[to]));
        }
    };
    let unsaved = row.dirty.then(|| div().size(px(16.)).flex_none().flex().items_center().justify_center().child(div().size(px(6.)).rounded_full().bg(muted)));
    let (path, remote, editable) = (row.path.clone(), row.machine.is_some(), row.editable);
    let (icon, color): (Icon, Hsla) = match row.kind.as_str() {
        FOLDER_KIND => (Icon::new(IconName::Folder), rgb(theme::FOLDER).into()),
        kind => (icons::project_icon(kind, cx), rgb(icons::project_color(kind, cx)).into()),
    };
    let chosen = tree.is_chosen(&Choice::Project(ix));
    let held = sliding::is_dragged(list, position, cx);
    let held_bg = match row.active {
        true => theme.sidebar.blend(active_bg),
        false => theme.sidebar.blend(hover),
    };
    let name_color = match row.active {
        true => rgb(theme::BRIGHT).into(),
        false => fg,
    };
    let threads = std::mem::take(&mut row.threads);
    let buttons = thread_buttons(ix, &row.owner, !threads.is_empty(), row.collapsed, shell, cx);
    let (dotted, listed) = match row.collapsed {
        true => (threads, Vec::new()),
        false => (Vec::new(), threads),
    };
    let dots = (!dotted.is_empty()).then(|| thread_dots(ix, &row.owner, dotted, tree, cx).flex_none());
    let branch = (!row.branch.is_empty()).then(|| branch_label(ix, row.branch.clone(), cx));
    let under_name = (branch.is_some() || dots.is_some()).then(|| h_flex().min_w_0().gap_2().children(branch).children(dots));
    let thread_rows: Vec<AnyElement> = families(listed, |thread| (&thread.id, thread.started_by.as_ref()))
        .into_iter()
        .map(|family| thread_family(ix, &row.owner, family, UNDER_TILE, row.selected.as_ref(), tree, cx))
        .collect();
    let row_element = h_flex()
        .id(("project", ix))
        .group(ROW_GROUP)
        .h(HEIGHT)
        .flex_none()
        .pl(INSET)
        .pr_2()
        .gap(GAP)
        .rounded(px(8.))
        .cursor_pointer()
        .map(|el| match (row.active, chosen) {
            (true, _) => el.bg(active_bg),
            (false, true) => el.bg(hover),
            (false, false) => el.hover(|s| s.bg(hover)),
        })
        .when(held, |el| el.bg(held_bg))
        .child(tile(icon, number, color, row.active, theme.sidebar))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .line_height(relative(NAME_LINES_HEIGHT))
                .child(div().font_weight(FontWeight::MEDIUM).truncate().text_color(name_color).child(row.name.clone()))
                .children(under_name),
        )
        .children(activity(&row))
        .children(unsaved)
        .child(buttons)
        .on_click(move |_, window, cx| {
            let _ = s_click.update(cx, |s, cx| s.resume_project(ix, window, cx));
        });
    let row_element = sliding::reorderable(row_element, list.clone(), position, Axis::Vertical, move_row, cx)
        .test_support()
        .context_menu(move |menu, _, _| {
            let (s1, s2, path) = (s_menu.clone(), s_menu.clone(), path.clone());
            let menu = menu
                .when(editable, |menu| {
                    menu.item(PopupMenuItem::new("Edit...").on_click(move |_, window, cx| {
                        let _ = s2.update(cx, |s, cx| s.open_edit_form(ix, window, cx));
                    }))
                })
                .item(PopupMenuItem::new("Remove Project").on_click(move |_, window, cx| {
                    let _ = s1.update(cx, |s, cx| s.close_project_at(ix, window, cx));
                }));
            menus::path_items(menu, move |_| Some(path.clone()), !remote)
        });
    let rows = v_flex()
        .gap(THREAD_GAP)
        .when(!thread_rows.is_empty(), |rows| rows.pb(THREAD_GAP))
        .child(row_element)
        .children(thread_rows);
    sliding::lifted(rows, list, position, cx)
}
