//! The rows of the Projects panel's projects: a tile of the project's kind, its name over
//! the dots of its chat's threads (as the chat's header shows them), and at its end what
//! it is doing (running, building) and whether it has unsaved files.

use std::path::PathBuf;
use std::rc::Rc;

use agent_chat_ui::active::{ActiveDot, dot as thread_dot, shown_dots};
use agent_chat_ui::theme::Palette;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::super::Shell;
use code_code_core::plugin::FOLDER_KIND;
use code_code_core::workspace::RunState;

use crate::theme;
use crate::ui::{icons, menus, sliding};

/// The height of a project's row.
const HEIGHT: Pixels = px(40.);
/// The width and height of the tile a project's row starts with.
pub(super) const TILE_SIZE: Pixels = px(26.);
/// The size of the icon in a row's tile, and of a machine's icon: whole pixels that leave
/// the same whole margin on each side of it, so it sits in the middle at any scale.
pub(super) const TILE_ICON_SIZE: Pixels = px(14.);
/// The space before a row's tile, and before a machine's icon, which lines up with it.
pub(super) const INSET: Pixels = px(10.);
/// The space between a row's tile and its name.
pub(super) const GAP: Pixels = px(10.);
/// The line height of a project's name and its dots, a little tighter than the text's.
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

/// The dots of the threads of row `ix`'s chat, as many as the chat's header shows, the
/// idle ones left out first and the others counted after them. Hovering one names its
/// thread; clicking it opens the thread in the project's chat.
fn thread_dots(ix: usize, threads: Vec<ActiveDot>, shell: &WeakEntity<Shell>, cx: &App) -> Div {
    let palette = Palette::of(cx);
    let states: Vec<_> = threads.iter().map(|thread| thread.state).collect();
    let shown = shown_dots(&states);
    let hidden = threads.len() - shown.len();
    let dots = threads.into_iter().enumerate().filter(|(at, _)| shown.contains(at)).map(|(_, thread)| {
        let says: SharedString = match thread.state.word() {
            Some(word) => format!("{} · {word}", thread.title).into(),
            None => thread.title.clone().into(),
        };
        let shell = shell.clone();
        let id = thread.id.0.clone();
        div()
            .id(SharedString::from(format!("thread-dot-{ix}-{id}")))
            .p(px(2.))
            .cursor_pointer()
            .child(thread_dot(thread.state, &palette))
            .tooltip(move |window, cx| Tooltip::new(says.clone()).build(window, cx))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                let _ = shell.update(cx, |shell, cx| shell.show_chat_thread(ix, id.clone(), cx));
            })
    });
    h_flex()
        .gap(px(2.))
        .ml(px(-2.))
        .children(dots)
        .when(hidden > 0, |row| row.child(div().pl_1().text_xs().text_color(cx.theme().muted_foreground).child(format!("+{hidden}"))))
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
/// of the engine's list: the tile of its kind, its name over its chat's dots, what it is doing,
/// and a dot while it has unsaved files. A right click edits one made from a form, and
/// removes it. Dragged, it slides up and down its list.
/// Its tile shows `number` instead of its kind while Alt picks a project by its number.
pub(super) fn project_row(mut row: Row, position: usize, number: Option<usize>, list: &ProjectList, order: &Rc<[usize]>, shell: &WeakEntity<Shell>, cx: &App) -> AnyElement {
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
    let held = sliding::is_dragged(list, position, cx);
    let held_bg = match row.active {
        true => theme.sidebar.blend(active_bg),
        false => theme.sidebar.blend(hover),
    };
    let name_color = match row.active {
        true => rgb(theme::BRIGHT).into(),
        false => fg,
    };
    let dots = (!row.threads.is_empty()).then(|| thread_dots(ix, std::mem::take(&mut row.threads), shell, cx));
    let row_element = h_flex()
        .id(("project", ix))
        .h(HEIGHT)
        .flex_none()
        .pl(INSET)
        .pr_2()
        .gap(GAP)
        .rounded(px(8.))
        .cursor_pointer()
        .when(row.active, |el| el.bg(active_bg))
        .when(!row.active, |el| el.hover(|s| s.bg(hover)))
        .when(held, |el| el.bg(held_bg))
        .child(tile(icon, number, color, row.active, theme.sidebar))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .line_height(relative(NAME_LINES_HEIGHT))
                .child(div().font_weight(FontWeight::MEDIUM).truncate().text_color(name_color).child(row.name.clone()))
                .children(dots),
        )
        .children(activity(&row))
        .children(unsaved)
        .on_click(move |_, window, cx| {
            let _ = s_click.update(cx, |s, cx| s.activate(ix, window, cx));
        });
    let row_element = sliding::reorderable(row_element, list.clone(), position, Axis::Vertical, move_row, cx)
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
    sliding::lifted(row_element, list, position, cx)
}
