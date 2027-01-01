//! The active thread switch shared by chat headers and the desktop title bar.
//! Hover previews the list, clicking pins it, and + starts a thread.

use std::collections::HashSet;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, ScrollHandle, Subscription, Window, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, canvas, div, point, prelude::FluentBuilder as _, px,
};
use code_code_touch_kit::{BRANCH_LINE, Branch, tree};
use loft_protocol::{ThreadId, ThreadStatus};

use super::{ChatView, Family, families, in_family_order};
use crate::active::{ActiveDot, DOT_SIZE, DotState, ThreadSet, dot, mark, shown_dots, tests_progress};
use crate::brand::agent_logo;
use crate::closing::{ThreadClose, close_idle};
use crate::press::ClaimsPress as _;
use crate::renaming::ThreadMenu as _;
use crate::spinner::Spinner;
use crate::store::StoreEvent;
use crate::theme::Palette;

/// The height of the switch on a desktop: its title bar, 34 tall, keeps 2 above and below it.
const SWITCH_HEIGHT: gpui_kit::Pixels = px(30.);

/// The room at the sides of the dots.
const DOTS_PADDING: gpui_kit::Pixels = px(9.);

/// On a phone: the room at the sides of the dots, and the size of the plus.
const PHONE_DOTS_PADDING: gpui_kit::Pixels = px(14.);
const PHONE_ICON_SIZE: gpui_kit::Pixels = px(20.);

/// How the switch's buttons look: almost as tall as the title bar on a desktop, as a
/// finger on a phone, on a surface of their own.
struct SwitchLook {
    height: gpui_kit::Pixels,
    dots_padding: gpui_kit::Pixels,
    fill: gpui_kit::Hsla,
    colors: ButtonCustomVariant,
}

impl SwitchLook {
    fn of(p: &Palette) -> Self {
        let (height, dots_padding, fill, pressed) = match p.phone {
            true => (p.touch, PHONE_DOTS_PADDING, p.background, p.hover),
            false => (SWITCH_HEIGHT, DOTS_PADDING, p.bar_fill(), p.bar_fill_pressed()),
        };
        let colors = p.ghost.color(fill).foreground(p.foreground).hover(pressed).active(pressed);
        Self { height, dots_padding, fill, colors }
    }

    /// `button`, the `ix`th of the `count` standing together, with `padding` at its sides.
    fn shaped(&self, button: Button, ix: usize, count: usize, padding: gpui_kit::Pixels) -> Button {
        code_code_touch_kit::grouped_button(button.custom(self.colors).bg(self.fill), ix, count, self.height, padding)
    }

    /// The button `id` of the threads whose `dots` it shows, more of them `loading`, the
    /// first of the `count` standing together.
    fn dots(&self, id: &'static str, dots: &[DotState], loading: bool, count: usize, p: &Palette) -> Button {
        let label = match loading {
            true => format!("Switch threads ({} active, loading)", dots.len()),
            false => format!("Switch threads ({} active)", dots.len()),
        };
        let button = Button::new(id)
            .accessibility_label(label)
            .min_w(self.height).child(dots_label(dots, loading, p));
        self.shaped(button, 0, count, self.dots_padding)
    }
}

/// The width of the drop-down of the active threads, where the screen has room
/// for it beside the chat's gutters.
const ACTIVE_LIST_WIDTH: gpui_kit::Pixels = px(400.);

/// How long the drop-down opened by the pointer waits once the pointer leaves, so it
/// can cross from the dots to the drop-down.
const HOVER_CLOSE_DELAY: Duration = Duration::from_millis(250);

/// How the drop-down of the active threads is open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ListOpen {
    #[default]
    Closed,
    /// While the pointer is over the dots or the drop-down.
    Hovered,
    /// Clicked open: until a click elsewhere.
    Pinned,
}

const HISTORY_PAGE: usize = 6;

pub struct ThreadSearch {
    input: Entity<InputState>,
    _changed: Subscription,
    limit: usize,
    scroll: ScrollHandle,
    cursor: Option<usize>,
    /// Whether the row the cursor went to is still to be scrolled into view.
    reveals: bool,
}

impl ThreadSearch {
    pub fn new<T: 'static>(window: &mut Window, cx: &mut Context<T>, current: fn(&mut T) -> Option<&mut Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).input_action(gpui_kit::TextInputAction::Search).placeholder("Search threads"));
        let changed = cx.subscribe(&input, move |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) && let Some(search) = current(this) {
                search.limit = HISTORY_PAGE;
                search.cursor = search.cursor.map(|_| 0);
                search.scroll = ScrollHandle::new();
                cx.notify();
            }
        });
        Self { input, _changed: changed, limit: HISTORY_PAGE, scroll: ScrollHandle::new(), cursor: None, reveals: false }
    }

    pub fn input(&self) -> Input {
        Input::new(&self.input).cleanable(true).prefix(Icon::new(IconName::Search).xsmall())
    }

    pub fn query(&self, cx: &gpui_kit::App) -> String {
        self.input.read(cx).value().trim().to_lowercase()
    }

    pub fn matches(query: &str, title: &str, project: &str) -> bool {
        query.is_empty() || title.to_lowercase().contains(query) || project.to_lowercase().contains(query)
    }

    pub fn scroll(&self) -> &ScrollHandle {
        &self.scroll
    }

    pub fn scrollbar(&self) -> Scrollbar {
        Scrollbar::vertical(&self.scroll).mode(ScrollbarMode::Always)
    }

    pub fn limit(&self) -> usize {
        self.limit
    }

    pub fn load_more(&mut self) {
        self.limit += HISTORY_PAGE;
    }
}

/// The drop-down of the active threads: how it is open, and where the pointer is.
#[derive(Default)]
pub struct ActiveList {
    open: ListOpen,
    search: Option<ThreadSearch>,
    over_dots: bool,
    over_list: bool,
    /// Closes the drop-down the pointer left, once [`HOVER_CLOSE_DELAY`] has passed.
    closing: Option<gpui_kit::Task<()>>,
}

impl ActiveList {
    fn is_open(&self) -> bool {
        self.open != ListOpen::Closed
    }

    pub(super) fn close(&mut self) {
        self.open = ListOpen::Closed;
        self.search = None;
        self.over_list = false;
        self.closing = None;
    }
}

/// A switch can span projects, so each row carries its own navigation target.
pub struct SwitchRow<T> {
    pub dot: ActiveDot,
    pub owner: T,
    pub project: Option<String>,
    pub key: String,
}

impl<T> SwitchRow<T> {
    fn height(&self) -> gpui_kit::Pixels {
        match self.project {
            Some(_) => NAMED_ROW_HEIGHT,
            None => ROW_HEIGHT,
        }
    }
}

/// The height of a row of the list, with its project's name under its title and without.
const NAMED_ROW_HEIGHT: gpui_kit::Pixels = px(44.);
const ROW_HEIGHT: gpui_kit::Pixels = px(32.);

/// The space before a row's dot, and between it and the line to the threads its thread started.
const ROW_INSET: gpui_kit::Pixels = px(8.);
const DOT_CLEARANCE: gpui_kit::Pixels = px(4.);

/// A row of the list as it is drawn, with what says where it goes among the others.
struct DrawnRow {
    id: ThreadId,
    /// The thread it goes under, if that one is listed.
    under: Option<ThreadId>,
    height: gpui_kit::Pixels,
    content: AnyElement,
}

/// The row of a thread over those of the threads its agent started, on branches on `surface`.
fn drawn_family(family: Family<DrawnRow>, surface: gpui_kit::Hsla, muted: gpui_kit::Hsla) -> AnyElement {
    let Family { row, children } = family;
    if children.is_empty() {
        return row.content;
    }
    let rise = (row.height - px(DOT_SIZE)) / 2. - DOT_CLEARANCE;
    let branches = children.into_iter().map(|child| Branch { row_height: child.row.height, content: drawn_family(child, surface, muted) }).collect();
    let under = tree(branches, rise, surface, muted).ml(ROW_INSET + (px(DOT_SIZE) - BRANCH_LINE) / 2.);
    v_flex().flex_none().child(row.content).child(under).into_any_element()
}

/// What scrolls the row it is laid over into the view of `scroll`, as little as that takes.
fn revealing(scroll: ScrollHandle) -> impl IntoElement {
    let reveal = move |row: Bounds<gpui_kit::Pixels>, window: &mut Window, cx: &mut App| {
        let view = scroll.bounds();
        let past = (view.top() - row.top()).max(px(0.)) + (view.bottom() - row.bottom()).min(px(0.));
        if past != px(0.) {
            let offset = scroll.offset();
            scroll.set_offset(point(offset.x, offset.y + past));
            window.defer(cx, |window, _| window.refresh());
        }
    };
    canvas(reveal, |_, _, _, _| {}).absolute().inset_0()
}

/// The phone's button of the active threads, whose `dots` it shows, more of them `loading`,
/// standing alone: it opens their drawer.
pub fn drawer_button(dots: &[DotState], loading: bool, p: &Palette) -> Button {
    opens_drawer(SwitchLook::of(p).dots("active-threads", dots, loading, 1, p))
}

fn opens_drawer(button: Button) -> Button {
    button.on_click(|_, window, cx| window.dispatch_action(Box::new(crate::workspace::ShowActiveThreads), cx))
}

/// The switch between the threads whose `dots` it shows, and the button that starts a
/// thread. A phone shows the switch while there are dots, or more of them `loading`.
pub fn thread_buttons<T: 'static>(
    dots: &[DotState],
    loading: bool,
    header: bool,
    p: &Palette,
    open: impl FnOnce(Button, &mut Context<T>) -> AnyElement,
    create: impl FnOnce(Button, &mut Context<T>) -> Button,
    cx: &mut Context<T>,
) -> AnyElement {
    let look = SwitchLook::of(p);
    let show_switch = !p.phone || loading || !dots.is_empty();
    let count = usize::from(show_switch) + 1;
    let (switch_id, new_id) = match header {
        true => ("header-active-threads", "header-new-thread"),
        false => ("active-threads", "new-thread-button"),
    };
    let dots = show_switch.then(|| {
        let trigger = look.dots(switch_id, dots, loading, count, p);
        match p.phone {
            true => opens_drawer(trigger).into_any_element(),
            false => open(trigger, cx),
        }
    });
    let plus = Icon::new(IconName::Plus);
    let plus = match p.phone {
        true => plus.size(PHONE_ICON_SIZE),
        false => plus.small(),
    };
    let new_thread = look.shaped(Button::new(new_id).icon(plus).w(look.height), count - 1, count, px(0.));
    let new_thread = create(new_thread, cx).into_any_element();
    let parts: Vec<_> = dots.into_iter().chain([new_thread]).collect();
    code_code_touch_kit::button_group(parts, look.height).into_any_element()
}

impl ChatView {
    /// The phone opens a single drawer across projects and machines. Those of this chat's
    /// machine are `loading` until it says which there are.
    pub fn set_drawer_dots(&mut self, dots: Vec<(Option<ThreadId>, DotState)>, loading: bool, cx: &mut Context<Self>) {
        if self.drawer_dots.as_ref() != Some(&dots) || self.drawer_loading != loading {
            self.drawer_dots = Some(dots);
            self.drawer_loading = loading;
            cx.notify();
        }
    }

    pub(super) fn render_thread_switch(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let dots: Vec<_> = if let Some(drawer) = self.drawer_dots.as_ref().filter(|_| p.phone) {
            let selected = self.store.read(cx).selected.as_ref();
            let mut dots: Vec<_> = drawer.iter().map(|(id, state)| {
                let mut dot = *state;
                dot.shown = id.is_some() && id.as_ref() == selected;
                dot
            }).collect();
            dots.sort_by_key(|dot| !dot.shown);
            dots
        } else {
            self.rows(ThreadSet::Active, cx).into_iter().map(|row| row.dot.state).collect()
        };
        if p.phone && dots.is_empty() {
            self.active_list.close();
        }
        let loading = self.drawer_loading || p.phone && !self.store.read(cx).knows_threads();
        thread_buttons(&dots, loading, !p.phone, p, |trigger, cx| self.render_dots(trigger, cx), |button, cx| {
            button.tooltip("New thread").on_click(cx.listener(|this, _, _, cx| this.start_new(cx)))
        }, cx)
    }

    /// Open the list of threads its dots open, wherever those are: here, or where the
    /// program showing the chat has them.
    pub(super) fn show_switch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if Palette::of(cx).phone || self.switch_in_title_bar {
            window.dispatch_action(Box::new(crate::workspace::ShowActiveThreads), cx);
            return;
        }
        self.pin_list(cx);
    }

    /// The popover of the active threads, opened by `trigger`.
    fn render_dots(&self, trigger: Button, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity().downgrade();
        let popover = Popover::new("active-threads-popover")
            .anchor(gpui_kit::Anchor::TopLeft)
            .p_0()
            .open(self.list().is_open())
            .on_open_change(cx.listener(|this, open: &bool, _, cx| this.on_list_open_change(*open, cx)))
            .trigger(trigger)
            .content(move |_, window, cx| {
                let p = Palette::of(cx);
                let height = window.viewport_size().height * 0.7;
                let width = ACTIVE_LIST_WIDTH.min(window.viewport_size().width - p.gutter * 2.);
                match view.upgrade() {
                    Some(view) => view.update(cx, |view, cx| view.render_active_list(width.into(), height, &p, window, cx)),
                    None => div().into_any_element(),
                }
            });
        div()
            .id("active-threads-dots")
            .h_full()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.list_mut().over_dots = *hovered;
                this.follow_pointer(cx);
            }))
            .child(popover)
            .into_any_element()
    }

    /// The pointer came over the dots or the drop-down, or left them: it opens the
    /// drop-down, which closes a moment after it left both, unless it was clicked open.
    fn follow_pointer(&mut self, cx: &mut Context<Self>) {
        let list = self.list_mut();
        let over = list.over_dots || list.over_list;
        match (list.open, over) {
            (ListOpen::Closed, true) => {
                list.open = ListOpen::Hovered;
                list.closing = None;
            }
            (ListOpen::Hovered, true) => list.closing = None,
            (ListOpen::Hovered, false) => {
                list.closing = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(HOVER_CLOSE_DELAY).await;
                    let _ = this.update(cx, |this, cx| {
                        let list = this.list();
                        if list.open == ListOpen::Hovered && !list.over_dots && !list.over_list {
                            this.list_mut().close();
                            cx.notify();
                        }
                    });
                }));
            }
            (ListOpen::Pinned, _) | (ListOpen::Closed, false) => {}
        }
        cx.notify();
    }

    /// The drop-down asks to open (the dots were clicked) or to close (a click elsewhere,
    /// or on the dots again). A click on the dots of a drop-down the pointer opened keeps
    /// it open.
    fn on_list_open_change(&mut self, open: bool, cx: &mut Context<Self>) {
        let list = self.list_mut();
        match (open, list.open) {
            (true, _) => {
                list.open = ListOpen::Pinned;
                list.closing = None;
            }
            (false, ListOpen::Hovered) if list.over_dots => list.open = ListOpen::Pinned,
            (false, _) => list.close(),
        }
        cx.notify();
    }
}

/// Active rows, closed rows and whether more closed rows are available.
type VisibleRows<T> = (Vec<SwitchRow<T>>, Vec<SwitchRow<T>>, bool);

pub trait ThreadSwitch: Sized + 'static {
    type Owner: Clone + 'static;
    fn list(&self) -> &ActiveList;
    fn list_mut(&mut self) -> &mut ActiveList;
    fn rows(&self, set: ThreadSet, cx: &gpui_kit::App) -> Vec<SwitchRow<Self::Owner>>;
    fn select(&mut self, owner: &Self::Owner, id: ThreadId, cx: &mut Context<Self>);
    fn close(&mut self, owner: &Self::Owner, id: &ThreadId, window: &mut Window, cx: &mut Context<Self>);
    fn close_idle(&mut self, cx: &mut Context<Self>);
    /// Ask in `window` for a new title of the thread `id` of `owner`, closed or not.
    fn rename(&mut self, owner: &Self::Owner, id: &ThreadId, window: &mut Window, cx: &mut Context<Self>);
    /// Whether a thread another one started is on a branch under it, rather than where the
    /// order of [`rows`](Self::rows) puts it.
    fn is_tree(&self) -> bool {
        true
    }
    fn hover_list(&mut self, _: bool, _: &mut Context<Self>) {
    }
    fn pin_list(&mut self, _: &mut Context<Self>) {
    }

    fn open_list(&mut self, focus_search: bool, window: &mut Window, cx: &mut Context<Self>) {
        let mut search = ThreadSearch::new(window, cx, |this| this.list_mut().search.as_mut());
        search.cursor = Some(0);
        if focus_search {
            search.input.update(cx, |input, cx| input.focus(window, cx));
        }
        self.list_mut().search = Some(search);
    }

    fn visible_rows(&self, cx: &gpui_kit::App) -> VisibleRows<Self::Owner> {
        let search = self.list().search.as_ref().expect("open list");
        let query = search.query(cx);
        let limit = search.limit();
        let mut dots = self.rows(ThreadSet::Active, cx);
        let mut history = self.rows(ThreadSet::History, cx);
        let active: HashSet<_> = dots.iter().map(|row| row.key.as_str()).collect();
        let matches = |row: &SwitchRow<Self::Owner>| ThreadSearch::matches(&query, &row.dot.title, row.project.as_deref().unwrap_or_default());
        history.retain(|row| !active.contains(row.key.as_str()) && matches(row));
        history.sort_by(|a, b| b.dot.touched_at_ms.cmp(&a.dot.touched_at_ms).then_with(|| b.key.cmp(&a.key)));
        dots.retain(matches);
        if self.is_tree() {
            dots = in_family_order(dots, |row| (&row.dot.id, row.dot.started_by.as_ref()));
        }
        let more = history.len() > limit;
        history.truncate(limit);
        (dots, history, more)
    }

    fn highlight(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(search) = &mut self.list_mut().search {
            search.cursor = Some(index);
            search.reveals = true;
            cx.notify();
        }
    }

    fn cursor(&self) -> usize {
        self.list().search.as_ref().and_then(|search| search.cursor).unwrap_or_default()
    }

    fn render_active_list(&mut self, width: gpui_kit::Length, height: gpui_kit::Pixels, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let search = self.list_mut().search.get_or_insert_with(|| ThreadSearch::new(window, cx, |this| this.list_mut().search.as_mut()));
        let query = search.query(cx);
        let cursor = search.cursor;
        let scroll = search.scroll().clone();
        let scrollbar = search.scrollbar();
        let reveals = std::mem::take(&mut search.reveals);
        let field = div().id("thread-search").test_support().flex_none();
        let input = match cursor {
            // Match gpui-kit's Command query box, including its divider.
            Some(_) => field.px_3().border_b_1().border_color(cx.theme().border).child(
                Input::new(&search.input).large()
                    .prefix(Icon::new(gpui_kit::component::IconName::Search).text_color(cx.theme().muted_foreground))
                    .appearance(false).p_0(),
            ),
            None => field.px_2().pt_2().child(search.input().small()),
        };
        let (dots, history, more) = self.visible_rows(cx);
        let active = dots.len();
        let cursor = cursor.map(|ix| ix.min((active + history.len()).saturating_sub(1)));
        let empty = dots.is_empty() && history.is_empty();
        let muted = cx.theme().muted_foreground;
        let (surface, aside) = (cx.theme().popover, match cursor {
            Some(_) => px(4.),
            None => px(6.),
        });
        let revealed = |ix: usize, row: AnyElement| {
            let reveal = (reveals && cursor == Some(ix)).then(|| revealing(scroll.clone()));
            div().relative().flex_none().child(row).children(reveal).into_any_element()
        };
        let heading = || {
            let row = h_flex().flex_none().items_center().px_3().text_xs();
            match cursor {
                Some(_) => row.py_1p5().font_weight(FontWeight::MEDIUM).text_color(muted),
                None => row.pt_2p5().pb_1().text_color(p.faint_foreground),
            }
        };
        let header = heading()
            .child(div().flex_1().child("ACTIVE THREADS"))
            .when(query.is_empty(), |header| header.child(
                div()
                    .id("close-idle").test_support()
                    .cursor_pointer()
                    .text_color(p.muted_foreground)
                    .hover(|d| d.text_color(p.foreground))
                    .claims_press()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_idle(cx);
                    }))
                    .child("Close idle"),
            ));
        let is_tree = self.is_tree();
        let open: Vec<_> = dots.into_iter().enumerate().map(|(ix, row)| {
            let selected = cursor.map_or(row.dot.state.shown, |at| at == ix);
            DrawnRow {
                id: row.dot.id.clone(),
                under: row.dot.started_by.clone().filter(|_| is_tree),
                height: row.height(),
                content: revealed(ix, self.render_switch_row(row, false, selected, p, cx)),
            }
        }).collect();
        v_flex()
            .id("active-threads-list")
            .relative()
            .w(width)
            .when(cursor.is_some(), |list| list.overflow_hidden().bg(cx.theme().popover).text_color(cx.theme().popover_foreground))
            .when(cursor.is_none(), |list| list.pb_1p5())
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.hover_list(*hovered, cx);
            }))
            .child(input.on_mouse_down(gpui_kit::MouseButton::Left, cx.listener(|this, _, _, cx| this.pin_list(cx))))
            .child(v_flex().id("active-threads-scroll").max_h(height - px(44.)).overflow_y_scroll().track_scroll(&scroll)
                .when(active > 0, |list| list.child(header))
                .children(families(open, |row| (&row.id, row.under.as_ref())).into_iter().map(|family| {
                    div().flex_none().mx(aside).child(drawn_family(family, surface, p.muted_foreground))
                }))
                .when(!history.is_empty(), |list| list.child(heading().child("CLOSED THREADS")))
                .children(history.into_iter().enumerate().map(|(ix, row)| {
                    let ix = active + ix;
                    div().flex_none().mx(aside).child(revealed(ix, self.render_switch_row(row, true, cursor == Some(ix), p, cx)))
                }))
                .when(more, |list| list.child(div().id("load-more-threads").test_support()
                    .flex_none().mx_1p5().py_2().rounded(px(7.)).text_center().text_sm().text_color(p.accent)
                    .cursor_pointer().hover(|d| d.bg(p.hover)).claims_press()
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(search) = &mut this.list_mut().search {
                            search.load_more();
                            cx.notify();
                        }
                    })).child("Load more")))
                .when(empty, |list| list.child(div().p_3().text_sm().text_color(p.muted_foreground).child("No threads found"))))
            .child(scrollbar)
            .into_any_element()
    }

    fn render_switch_row(&self, row: SwitchRow<Self::Owner>, closed: bool, selected: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let height = row.height();
        let SwitchRow { dot: dot_of, owner, project, key } = row;
        let (close_owner, renamed_owner) = (owner.clone(), owner.clone());
        let (open_id, close_id, renamed_id) = (dot_of.id.clone(), dot_of.id.clone(), dot_of.id.clone());
        let (list, title) = (cx.entity().downgrade(), dot_of.title.clone());
        let rename = move |window: &mut Window, cx: &mut App| {
            let _ = list.update(cx, |list, cx| list.rename(&renamed_owner, &renamed_id, window, cx));
        };
        let word = dot_of.state.word().map(|word| {
            let label = div().flex_none().text_xs().child(word);
            match dot_of.state.status {
                ThreadStatus::WaitingApproval => label.px_1p5().rounded(px(5.)).bg(p.warning_soft).text_color(p.warning),
                _ => label.text_color(p.faint_foreground),
            }
        });
        let waits_for = dot_of.says().filter(|_| dot_of.state.waits).map(SharedString::from);
        let tests = tests_progress(&dot_of, p);
        let close = (!closed).then(|| div()
            .id(SharedString::from(format!("close-active-{key}"))).test_support()
            .flex_none()
            .size(px(20.))
            .rounded(px(5.))
            .flex()
            .items_center()
            .justify_center()
            .text_color(p.faint_foreground)
            .hover(|d| d.bg(p.hover).text_color(p.foreground))
            .tooltip(|window, cx| Tooltip::new("Close the thread").build(window, cx))
            .child(Icon::new(IconName::Close).xsmall())
            .claims_press()
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.close(&close_owner, &close_id, window, cx);
            })));
        let id = match closed {
            true => SharedString::from(format!("closed-{key}")),
            false => SharedString::from(format!("active-{key}")),
        };
        let palette = self.list().search.as_ref().is_some_and(|search| search.cursor.is_some());
        let content = h_flex().id(id).role(gpui_kit::Role::ListBoxOption).aria_label(dot_of.title.clone()).aria_selected(selected)
            .flex_none().h(height).px(ROW_INSET).gap_2()
            .items_center()
            .cursor_pointer()
            .when(palette, |row| row.rounded(cx.theme().radius)
                .when(selected, |row| row.bg(cx.theme().accent).text_color(cx.theme().accent_foreground)))
            .when(!palette, |row| row.rounded(px(7.)).when(selected, |row| row.bg(p.selected)))
            .when(!selected, |row| row.hover(|d| d.bg(p.hover)))
            .when_some(waits_for, |row, says| row.tooltip(move |window, cx| Tooltip::new(says.clone()).build(window, cx)))
            .when(!closed, |row| row.child(mark(&dot_of, p)))
            .children(agent_logo(&dot_of.harness, px(16.), p))
            .child(v_flex().flex_1().min_w_0()
                .child(div().truncate()
                    .text_sm()
                    .when(dot_of.state.unread(), |d| d.font_weight(FontWeight::SEMIBOLD))
                    .when(dot_of.state.lead, |d| d.text_color(p.lead))
                    .child(dot_of.title))
                .children(project.map(|name| div().truncate().text_xs().text_color(p.muted_foreground).child(name))))
            .children(tests)
            .children(word)
            .children(close);
        content.claims_press().on_click(cx.listener(move |this, _, _, cx| {
            this.select(&owner, open_id.clone(), cx);
            cx.notify();
        }))
        // The list the pointer opened would close with the menu once the pointer is over that.
        .on_mouse_down(gpui_kit::MouseButton::Right, cx.listener(|this, _, _, cx| this.pin_list(cx)))
        .test_support().thread_menu(title, p.phone, rename)
    }
}

impl ThreadSwitch for ChatView {
    fn hover_list(&mut self, hovered: bool, cx: &mut Context<Self>) {
        self.active_list.over_list = hovered;
        self.follow_pointer(cx);
    }

    fn pin_list(&mut self, cx: &mut Context<Self>) {
        self.on_list_open_change(true, cx);
    }

    type Owner = ();

    fn list(&self) -> &ActiveList {
        &self.active_list
    }

    fn list_mut(&mut self) -> &mut ActiveList {
        &mut self.active_list
    }

    fn rows(&self, set: ThreadSet, cx: &gpui_kit::App) -> Vec<SwitchRow<()>> {
        let store = self.store.read(cx);
        if set == ThreadSet::History {
            return store.listed_threads().filter_map(ActiveDot::history).map(|dot| SwitchRow {
                key: dot.id.0.clone(),
                dot,
                owner: (),
                project: None,
            }).collect();
        }
        store.active_threads().into_iter().map(|(active, thread)| SwitchRow {
            dot: ActiveDot::of(&active, thread, store.selected.as_ref()),
            owner: (),
            project: None,
            key: thread.id.0.clone(),
        }).collect()
    }

    fn select(&mut self, _: &(), id: ThreadId, cx: &mut Context<Self>) {
        self.active_list.close();
        self.open_listed(id, cx);
    }

    fn close(&mut self, _: &(), id: &ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        self.close_active(id, window, cx);
    }

    fn close_idle(&mut self, cx: &mut Context<Self>) {
        let idle = self.store.read(cx).idle_threads();
        let threads = idle.into_iter().map(|id| ThreadClose::of_chat(self.store.clone(), id, cx)).collect();
        close_idle(threads, cx);
    }

    fn rename(&mut self, _: &(), id: &ThreadId, _: &mut Window, cx: &mut Context<Self>) {
        let thread_id = id.clone();
        self.store.update(cx, |_, cx| cx.emit(StoreEvent::RenameThread { thread_id }));
    }
}

impl ChatView {
    /// Close the active thread `id` with everything it started, asking first when something
    /// of it still runs; when it is the one shown, the active thread used last shows if there is
    /// one, else the list of threads ([`Self::show_threads`]).
    pub fn close_active(&mut self, id: &ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        let close = ThreadClose::of_chat(self.store.clone(), id.clone(), cx);
        let close = match self.shown_thread(cx).as_ref() == Some(id) {
            true => close.showing_next(),
            false => close,
        };
        close.ask(window, cx);
    }
}

/// The dots of the active threads, at most so many, with how many more there are, and a
/// spinner while others are `loading`.
fn dots_label(states: &[DotState], loading: bool, p: &Palette) -> gpui_kit::Div {
    if states.is_empty() && !loading {
        return h_flex().child(Icon::new(IconName::Clock).small());
    }
    let shown = shown_dots(states);
    let hidden = states.len() - shown.len();
    h_flex()
        .gap(px(5.))
        .items_center()
        .children(shown.iter().map(|ix| dot(states[*ix], p)))
        .when(hidden > 0, |d| d.child(div().text_xs().child(format!("+{hidden}"))))
        .when(loading, |d| d.child(Spinner::new().xsmall().color(p.muted_foreground)))
}
