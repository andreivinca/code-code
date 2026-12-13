//! The rows of the Projects panel: a project's, and what it shares with a machine's (the
//! avatar, the name over the detail, how a machine out of reach is told).

use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::super::Shell;
use super::guides::{self, Guide};
use code_code_core::plugin::FOLDER_KIND;
use code_code_core::plugin::remote::Connection;
use code_code_core::workspace::RunState;

use crate::theme;
use crate::ui::{icons, menus, sliding};

/// The least height of a row: an avatar and the space around it.
pub(super) const MIN_HEIGHT: Pixels = px(44.);
/// The width and height of a row's avatar.
const AVATAR_SIZE: Pixels = px(32.);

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
    pub(super) detail: SharedString,
    pub(super) path: PathBuf,
    pub(super) active: bool,
    pub(super) run_state: Option<RunState>,
    pub(super) dirty: bool,
    /// The machine the project runs on; `None` for this one.
    pub(super) machine: Option<String>,
    /// Whether the Chat panel shows the project's chat.
    pub(super) chat_shown: bool,
}

/// The round mark a row starts with: `icon` in `color`. A project's is filled and
/// carries its run state; a machine's is a ring.
pub(super) fn avatar(icon: Icon, color: Hsla) -> Div {
    div().size(AVATAR_SIZE).flex_none().flex().items_center().justify_center().rounded_full().child(icon.small().text_color(color))
}

/// A row's name in `name_color`, with `mark` after it when it has one, over its `detail`
/// when it has one; both are cut where the row ends.
pub(super) fn title_column(name: SharedString, name_color: Hsla, mark: Option<Icon>, detail: Option<SharedString>, muted: Hsla) -> Div {
    v_flex()
        .flex_1()
        .min_w_0()
        .child(h_flex().gap_1().min_w_0().child(div().text_sm().truncate().text_color(name_color).child(name)).children(mark))
        .children(detail.map(|detail| div().text_xs().truncate().text_color(muted).child(detail)))
}

/// What a row says of a machine this engine does not reach now; `None` while it does,
/// or has not tried.
pub(super) fn reach(connection: &Connection) -> Option<&'static str> {
    match connection {
        Connection::Idle | Connection::Online => None,
        Connection::Connecting => Some("connecting"),
        Connection::Offline(_) => Some("offline"),
    }
}

/// The row of a project, with the tree's `guides` beside it, at `position` of `list`, whose
/// rows show the projects at `order` of the engine's list: its icon as an avatar with its run state as a status dot, its name
/// and detail, a button that shows its chat, and a button that closes it. Dragged, it slides up and down its list.
pub(super) fn project_row(
    row: Row,
    position: usize,
    guides: &[Guide],
    list: &ProjectList,
    order: &Rc<[usize]>,
    shell: &WeakEntity<Shell>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let (fg, muted, hover, active_bg) = (theme.foreground, theme.muted_foreground, theme.list_hover, theme.list_active);
    let ix = row.ix;
    let group: SharedString = format!("project-{ix}").into();
    let dot: Option<Hsla> = match row.run_state {
        Some(RunState::Building) => Some(rgb(theme::BUSY).into()),
        Some(RunState::Running) => Some(rgb(theme::RUNNING).into()),
        _ => None,
    };
    let (s_click, s_close, s_menu, s_move, s_chat) = (shell.clone(), shell.clone(), shell.clone(), shell.clone(), shell.clone());
    let order = order.clone();
    let move_row = move |from: usize, to: usize, _: &mut Window, cx: &mut App| {
        if let Some(shell) = s_move.upgrade() {
            shell.read(cx).ide().update(|ide| ide.move_project(order[from], order[to]));
        }
    };
    let close = div()
        .id(("close-project", ix))
        .size(px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_sm()
        .hover(|s| s.bg(hover))
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            let _ = s_close.update(cx, |s, cx| s.close_project_at(ix, window, cx));
        })
        .map(|el| {
            if row.dirty {
                el.child(div().size(px(6.)).rounded_full().bg(muted).group_hover(group.clone(), |s| s.invisible()))
            } else {
                el.child(div().invisible().group_hover(group.clone(), |s| s.visible()).child(Icon::new(IconName::Close).xsmall().text_color(muted)))
            }
        });
    let (chat_tooltip, chat_color) = if row.chat_shown {
        ("Hide Chat", fg)
    } else {
        ("Chat with an Agent", muted)
    };
    let chat = div()
        .id(("chat-project", ix))
        .size(px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_sm()
        .hover(|s| s.bg(hover))
        .when(!row.chat_shown, |el| el.invisible().group_hover(group.clone(), |s| s.visible()))
        .child(Icon::new(AssetIcon::MessageSquare).xsmall().text_color(chat_color))
        .tooltip(move |window, cx| Tooltip::new(chat_tooltip).build(window, cx))
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            let _ = s_chat.update(cx, |s, cx| s.toggle_chat(ix, cx));
        });
    let (path, remote) = (row.path.clone(), row.machine.is_some());
    let (icon, color): (Icon, Hsla) = match row.kind.as_str() {
        FOLDER_KIND => (Icon::new(IconName::Folder), rgb(theme::FOLDER).into()),
        kind => (Icon::default().path(icons::project_icon(kind)), rgb(theme::ACCENT).into()),
    };
    let row_bg = if row.active {
        theme.sidebar.blend(active_bg)
    } else {
        theme.sidebar
    };
    let avatar = avatar(icon, color)
        .relative()
        .bg(color.opacity(0.15))
        .when_some(dot, |el, dot| {
            // The ring takes the row's color, so the dot stands apart from the avatar.
            el.child(
                div()
                    .absolute()
                    .right(px(-1.))
                    .bottom(px(-1.))
                    .size(px(11.))
                    .rounded_full()
                    .border_2()
                    .border_color(row_bg)
                    .bg(dot)
                    .when(!row.active, |el| el.group_hover(group.clone(), |s| s.border_color(theme.sidebar.blend(hover)))),
            )
        });
    let held = sliding::is_dragged(list, position, cx);
    let held_bg = if row.active {
        row_bg
    } else {
        theme.sidebar.blend(hover)
    };
    let name_color = if row.active {
        fg
    } else {
        muted
    };
    let detail = (!row.detail.is_empty()).then(|| row.detail.clone());
    let row_element = h_flex()
        .id(("project", ix))
        .group(group.clone())
        .relative()
        .min_h(MIN_HEIGHT)
        .pl(guides::indent(guides.len()))
        .pr_2()
        .py_1()
        .gap_2()
        .cursor_pointer()
        .when(row.active, |el| el.bg(active_bg))
        .when(!row.active, |el| el.hover(|s| s.bg(hover)))
        .when(held, |el| el.bg(held_bg))
        .child(avatar)
        .child(title_column(row.name.clone(), name_color, None, detail, muted))
        .child(chat)
        .child(close)
        .on_click(move |_, window, cx| {
            let _ = s_click.update(cx, |s, cx| s.activate(ix, window, cx));
        });
    let row_element = sliding::reorderable(row_element, list.clone(), position, Axis::Vertical, move_row, cx)
        .context_menu(move |menu, _, _| {
            let (s1, path) = (s_menu.clone(), path.clone());
            let menu = menu.item(PopupMenuItem::new("Remove Project").on_click(move |_, window, cx| {
                let _ = s1.update(cx, |s, cx| s.close_project_at(ix, window, cx));
            }));
            menus::path_items(menu, move |_| Some(path.clone()), !remote)
        });
    sliding::lifted(row_element, list, position, cx)
}

/// The line under a project's name: the plugin's detail and, for a project of
/// another machine, that machine and whether this engine reaches it.
pub(super) fn detail(detail: &str, remote: Option<(String, Connection)>) -> String {
    let Some((location, connection)) = remote else {
        return detail.to_string();
    };
    let place = match reach(&connection) {
        Some(reach) => format!("{location} ({reach})"),
        None => location,
    };
    match detail.is_empty() {
        true => place,
        false => format!("{place} · {detail}"),
    }
}
