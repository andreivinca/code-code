//! The active thread switch shared by chat headers and the desktop title bar.
//! Hover previews the list, clicking pins it, and + starts a thread.

use std::time::Duration;

use code_code_touch_kit::{SheetHeader, sheet_body, sheet_detail, sheet_group, sheet_row};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div, prelude::FluentBuilder as _, px,
};
use loft_protocol::ThreadId;

use super::ChatView;
use crate::active::{ActiveDot, DotState, dot, shown_dots};
use crate::brand::agent_logo;
use crate::press::ClaimsPress as _;
use crate::theme::Palette;

/// The height of the switch, as the header's other buttons.
const SWITCH_HEIGHT: gpui_kit::Pixels = px(28.);

/// On a desktop, whose header has no card to fill the switch with: the switch's
/// fill, the foreground laid over the header as the phone's card is laid over
/// its page (Sabra2's `floatingSurface`, at 0x17 alpha), and the same again
/// while pressed.
const DESKTOP_FILL_OPACITY: f32 = 0x17 as f32 / 255.;
const DESKTOP_PRESSED_OPACITY: f32 = 2. * DESKTOP_FILL_OPACITY;

/// The room at the sides of the dots.
const DOTS_PADDING: gpui_kit::Pixels = px(9.);

/// On a phone: the room at the sides of the dots, and the size of the plus.
const PHONE_DOTS_PADDING: gpui_kit::Pixels = px(14.);
const PHONE_ICON_SIZE: gpui_kit::Pixels = px(20.);

/// How big the switch's buttons are: as the header's other buttons on a desktop,
/// as a finger on a phone.
struct SwitchSize {
    height: gpui_kit::Pixels,
    dots_padding: gpui_kit::Pixels,
}

impl SwitchSize {
    fn of(p: &Palette) -> Self {
        match p.phone {
            true => Self { height: p.touch, dots_padding: PHONE_DOTS_PADDING },
            false => Self { height: SWITCH_HEIGHT, dots_padding: DOTS_PADDING },
        }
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

/// The drop-down of the active threads: how it is open, and where the pointer is.
#[derive(Default)]
pub struct ActiveList {
    open: ListOpen,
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

pub trait ThreadSwitch: Sized + 'static {
    const IN_HEADER: bool;
    type Owner: Clone + 'static;
    fn list(&self) -> &ActiveList;
    fn list_mut(&mut self) -> &mut ActiveList;
    fn rows(&self, cx: &gpui_kit::App) -> Vec<SwitchRow<Self::Owner>>;
    fn select(&mut self, owner: &Self::Owner, id: ThreadId, cx: &mut Context<Self>);
    fn close(&mut self, owner: &Self::Owner, id: &ThreadId, cx: &mut Context<Self>);
    fn close_idle(&mut self, cx: &mut Context<Self>);
    fn create(&mut self, cx: &mut Context<Self>);

    fn render_thread_switch(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let header = Self::IN_HEADER && !p.phone;
        let size = SwitchSize::of(p);
        let dots = self.rows(cx);
        if dots.is_empty() {
            self.list_mut().close();
        }
        let count = usize::from(!dots.is_empty()) + 1;
        let fill = match p.phone {
            true => p.background,
            false => p.foreground.opacity(DESKTOP_FILL_OPACITY),
        };
        let pressed = match p.phone {
            true => p.hover,
            false => p.foreground.opacity(DESKTOP_PRESSED_OPACITY),
        };
        let look = p.ghost.color(fill).foreground(p.foreground).hover(pressed).active(pressed);
        let shaped = |button: Button, ix: usize| code_code_touch_kit::grouped_button(button.custom(look).bg(fill), ix, count, size.height);
        let dots = (!dots.is_empty()).then(|| {
            let trigger = shaped(Button::new(if header { "header-active-threads" } else { "active-threads" }).px(size.dots_padding).min_w(size.height).child(dots_label(&dots, p)), 0);
            if p.phone {
                trigger.on_click(cx.listener(|_, _, window, cx| {
                    let view = cx.entity();
                    code_code_touch_kit::bottom_sheet(window, cx, |_| {}, move |_, cx| {
                        let p = Palette::of(cx);
                        let (rows, close_idle) = view.update(cx, |chat, cx| {
                            let rows = chat.rows(cx).into_iter().map(|dot| chat.render_active_row(dot, &p, cx)).collect::<Vec<_>>();
                            let close_idle = code_code_touch_kit::pressable(
                                "close-idle", h_flex().items_center().text_color(p.accent).child("Close idle"),
                                p.touch, p.accent, cx.listener(|this, _, window, cx| {
                                    code_code_touch_kit::close_bottom_sheet(window, cx);
                                    this.close_idle(cx);
                                }),
                            );
                            (rows, close_idle)
                        });
                        let height = px(70. + rows.len() as f32 * 57.);
                        let count = rows.len();
                        let header = SheetHeader::new("Active threads", IconName::MessageSquare)
                            .subtitle(None, if count == 1 { "1 thread".to_string() } else { format!("{count} threads") });
                        let list = sheet_group(rows, cx);
                        let body = sheet_body()
                            .child(list.id("active-threads-list").test_support())
                            .child(h_flex().justify_end().child(close_idle));
                        (header, height, body)
                    });
                })).into_any_element()
            } else {
                self.render_dots(trigger, cx)
            }
        });
        let plus = Icon::new(IconName::Plus);
        let plus = match p.phone {
            true => plus.size(PHONE_ICON_SIZE),
            false => plus.small(),
        };
        let new_thread = shaped(Button::new(if header { "header-new-thread" } else { "new-thread-button" }).icon(plus).w(size.height), count - 1)
            .tooltip("New thread")
            .on_click(cx.listener(|this, _, _, cx| this.create(cx)))
            .into_any_element();
        let parts: Vec<_> = dots.into_iter().chain([new_thread]).collect();
        code_code_touch_kit::button_group(parts, size.height).into_any_element()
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
                    Some(view) => view.update(cx, |view, cx| view.render_active_list(width, height, &p, cx)),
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

    /// The drop-down of the active threads: each with its dot, agent, title and state,
    /// a click on one opens it and its × closes it; `width` wide.
    fn render_active_list(&self, width: gpui_kit::Pixels, height: gpui_kit::Pixels, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let dots = self.rows(cx);
        let header = h_flex()
            .items_center()
            .px_3()
            .pt_2p5()
            .pb_1()
            .text_xs()
            .text_color(p.faint_foreground)
            .child(div().flex_1().child("ACTIVE THREADS"))
            .child(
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
            );
        v_flex()
            .id("active-threads-list")
            .w(width)
            .pb_1p5()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.list_mut().over_list = *hovered;
                this.follow_pointer(cx);
            }))
            .child(header)
            .child(v_flex().id("active-threads-scroll").max_h(height).overflow_y_scroll()
                .children(dots.into_iter().map(|dot| self.render_active_row(dot, p, cx))))
            .into_any_element()
    }

    /// The row of an active thread in the drop-down.
    fn render_active_row(&self, row: SwitchRow<Self::Owner>, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let SwitchRow { dot: dot_of, owner, project, key } = row;
        let close_owner = owner.clone();
        let phone = p.phone;
        let (open_id, close_id) = (dot_of.id.clone(), dot_of.id.clone());
        let word = dot_of.state.word().map(|word| {
            let label = div().flex_none().text_xs().when(phone, sheet_detail).child(word);
            match dot_of.state {
                DotState::Waiting => label.px_1p5().rounded(px(5.)).bg(p.warning_soft).text_color(p.warning),
                _ => label.text_color(if phone { p.muted_foreground } else { p.faint_foreground }),
            }
        });
        let close = div()
            .id(SharedString::from(format!("close-active-{key}"))).test_support()
            .flex_none()
            .size(if phone { p.touch } else { px(20.) })
            .rounded(px(5.))
            .flex()
            .items_center()
            .justify_center()
            .text_color(p.faint_foreground)
            .hover(|d| d.bg(p.hover).text_color(p.foreground))
            .tooltip(|window, cx| Tooltip::new("Close the thread").build(window, cx))
            .child(if phone { Icon::new(IconName::Close).with_size(px(16.)) } else { Icon::new(IconName::Close).xsmall() })
            .claims_press()
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                if phone {
                    code_code_touch_kit::close_bottom_sheet(window, cx);
                }
                this.close(&close_owner, &close_id, cx);
            }));
        let id = SharedString::from(format!("active-{key}"));
        let content = if phone {
            sheet_row().min_h(px(56.)).pr(px(6.)).py_0()
        } else {
            h_flex().flex_none().mx_1p5().px_2().py_1p5()
        };
        let content = content.gap_2()
            .items_center()
            .rounded(px(7.))
            .cursor_pointer()
            .when(!phone && dot_of.state == DotState::Shown, |row| row.bg(p.selected))
            .when(!phone, |row| row.hover(|d| d.bg(p.hover)))
            .child(dot(dot_of.state, p))
            .child(div().flex_none().child(agent_logo(&dot_of.harness, px(16.), p)))
            .child(v_flex().flex_1().min_w_0()
                .child(div().truncate()
                    .when(!phone, |d| d.text_sm())
                    .when(dot_of.state == DotState::Unread || (phone && dot_of.state == DotState::Shown), |d| d.font_weight(FontWeight::SEMIBOLD))
                    .child(dot_of.title))
                .children(project.map(|name| div().truncate().text_xs().text_color(p.muted_foreground).child(name))))
            .children(word)
            .child(close);
        let open = cx.listener(move |this, _, window, cx| {
            if phone {
                code_code_touch_kit::close_bottom_sheet(window, cx);
            }
            this.list_mut().close();
            this.select(&owner, open_id.clone(), cx);
            cx.notify();
        });
        if phone {
            code_code_touch_kit::pressable(id, content, p.touch, p.foreground, open)
        } else {
            content.id(id).claims_press().on_click(open).test_support().into_any_element()
        }
    }
}

impl ThreadSwitch for ChatView {
    const IN_HEADER: bool = true;
    type Owner = ();

    fn list(&self) -> &ActiveList { &self.active_list }
    fn list_mut(&mut self) -> &mut ActiveList { &mut self.active_list }

    fn rows(&self, cx: &gpui_kit::App) -> Vec<SwitchRow<()>> {
        let store = self.store.read(cx);
        store.active_threads().into_iter().map(|(active, thread)| SwitchRow {
            dot: ActiveDot::of(&active, thread, store.selected.as_ref()),
            owner: (),
            project: None,
            key: thread.id.0.clone(),
        }).collect()
    }

    fn select(&mut self, _: &(), id: ThreadId, cx: &mut Context<Self>) {
        self.open_listed(id, cx);
    }

    fn close(&mut self, _: &(), id: &ThreadId, cx: &mut Context<Self>) {
        self.close_active(id, cx);
    }

    fn close_idle(&mut self, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| store.close_idle(cx));
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        self.start_new(cx);
    }
}

impl ChatView {
    /// Close the active thread `id`; when it is the one shown, the next active thread
    /// shows if there is one.
    pub fn close_active(&mut self, id: &ThreadId, cx: &mut Context<Self>) {
        let shown = self.shown_thread(cx).as_ref() == Some(id);
        self.store.update(cx, |store, cx| store.close_active(id, cx));
        if !shown {
            return;
        }
        let next = self.store.read(cx).active_threads().first().map(|(active, _)| active.id.clone());
        match next {
            Some(next) => self.open_listed(next, cx),
            None => {
                self.active_list.close();
                if self.search.is_none() {
                    self.store.update(cx, |store, cx| store.clear_selection(cx));
                }
                self.show_threads(cx);
            }
        }
    }
}

/// The dots of the active threads, at most so many, with how many more there are.
fn dots_label<T>(dots: &[SwitchRow<T>], p: &Palette) -> gpui_kit::Div {
    let states: Vec<DotState> = dots.iter().map(|row| row.dot.state).collect();
    let shown = shown_dots(&states);
    let hidden = dots.len() - shown.len();
    h_flex()
        .gap(px(5.))
        .items_center()
        .children(shown.iter().map(|ix| dot(states[*ix], p)))
        .when(hidden > 0, |d| d.child(div().text_xs().child(format!("+{hidden}"))))
}
