//! The thread switch at the start of a thread's header: one grouped button whose parts
//! go back to the list of threads (not on a phone, whose Back goes there), show the active threads (one dot each, opening a
//! drop-down of them to switch to or close) and start a new thread. The drop-down opens
//! while the pointer is over the dots or over it, and stays open once the dots are
//! clicked, until a click elsewhere.

use std::time::Duration;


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
use crate::theme::{GHOST_HOVER_OPACITY, Palette};

/// The height of the switch, as the header's other buttons.
const SWITCH_HEIGHT: gpui_kit::Pixels = px(28.);

/// On a phone: the room at the sides of the dots, and the size of the plus.
const PHONE_DOTS_PADDING: gpui_kit::Pixels = px(14.);
const PHONE_ICON_SIZE: gpui_kit::Pixels = px(20.);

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
pub(super) struct ActiveList {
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

    fn close(&mut self) {
        self.open = ListOpen::Closed;
        self.over_list = false;
        self.closing = None;
    }
}

impl ChatView {
    /// The active threads as the switch shows them, the latest to become active first.
    fn dots(&self, cx: &gpui_kit::App) -> Vec<ActiveDot> {
        let store = self.store.read(cx);
        let shown = store.selected.as_ref();
        store.active_threads().into_iter().map(|(active, thread)| ActiveDot::of(&active, thread, shown)).collect()
    }

    /// The thread switch: back to the list, except on a phone, whose Back goes
    /// there; the active threads' dots; a new thread.
    pub(super) fn render_thread_switch(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        match crate::layout::Layout::of(cx).is_phone() {
            true => self.render_phone_switch(p, cx),
            false => self.render_desktop_switch(p, cx),
        }
    }

    /// The switch as one grouped button, its parts apart by dividers.
    fn render_desktop_switch(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let fill = p.accent.opacity(GHOST_HOVER_OPACITY);
        let segment = |id: &'static str| {
            h_flex()
                .id(id)
                .h_full()
                .items_center()
                .cursor_pointer()
                .hover(move |d| d.bg(fill))
                .claims_press()
        };
        let divider = || div().flex_none().w_px().h(px(16.)).bg(p.foreground.opacity(0.15));
        let dots = self.dots(cx);
        h_flex()
            .flex_none()
            .h(SWITCH_HEIGHT)
            .items_center()
            .rounded(px(8.))
            .bg(fill)
            .text_color(p.foreground)
            .child(
                segment("show-threads")
                    .rounded_l(px(8.))
                    .pl(px(8.))
                    .pr(px(10.))
                    .gap_1()
                    .text_sm()
                    .child(Icon::new(IconName::ChevronLeft).small())
                    .child("Threads")
                    .tooltip(|window, cx| Tooltip::new("All threads").build(window, cx))
                    .on_click(cx.listener(|this, _, _, cx| this.show_threads(cx)))
                    .test_support(),
            )
            .child(divider())
            .when(!dots.is_empty(), |switch| {
                let trigger = Button::new("active-threads")
                    .custom(p.ghost.foreground(p.foreground))
                    .small()
                    .rounded(px(0.))
                    .h(SWITCH_HEIGHT)
                    .px(px(9.))
                    .child(dots_label(&dots, p));
                switch.child(self.render_dots(trigger, cx)).child(divider())
            })
            .child(
                segment("new-thread-button")
                    .rounded_r(px(8.))
                    .px(px(7.))
                    .child(Icon::new(IconName::Plus).small())
                    .tooltip(|window, cx| Tooltip::new("New thread").build(window, cx))
                    .on_click(cx.listener(|this, _, _, cx| this.start_new(cx))),
            )
            .into_any_element()
    }

    /// The switch as a phone's top bar groups its buttons, as tall as a
    /// finger: the active threads' dots, at least as wide as the new thread's
    /// button, then a new thread. They are filled
    /// with the chat's card, set on the button itself: a custom look fills
    /// with a fifth of its color only.
    fn render_phone_switch(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let dots = self.dots(cx);
        let count = 1 + usize::from(!dots.is_empty());
        let look = p.ghost.color(p.background).foreground(p.foreground).hover(p.hover).active(p.hover);
        let shaped = |button: Button, ix: usize| code_code_touch_kit::grouped_button(button.custom(look).bg(p.background), ix, count, p.touch);
        let dots = (!dots.is_empty()).then(|| {
            let trigger = shaped(Button::new("active-threads").px(PHONE_DOTS_PADDING).min_w(p.touch).child(dots_label(&dots, p)), 0);
            self.render_dots(trigger, cx)
        });
        let new_thread = shaped(Button::new("new-thread-button").icon(Icon::new(IconName::Plus).size(PHONE_ICON_SIZE)).w(p.touch), count - 1)
            .on_click(cx.listener(|this, _, _, cx| this.start_new(cx)));
        code_code_touch_kit::button_group(dots.into_iter().chain([new_thread.into_any_element()])).into_any_element()
    }

    /// The popover of the active threads, opened by `trigger`.
    fn render_dots(&self, trigger: Button, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity().downgrade();
        let popover = Popover::new("active-threads-popover")
            .anchor(gpui_kit::Anchor::TopLeft)
            .p_0()
            .open(self.active_list.is_open())
            .on_open_change(cx.listener(|this, open: &bool, _, cx| this.on_list_open_change(*open, cx)))
            .trigger(trigger)
            .content(move |_, window, cx| {
                let p = Palette::of(cx);
                let width = ACTIVE_LIST_WIDTH.min(window.viewport_size().width - p.gutter * 2.);
                match view.upgrade() {
                    Some(view) => view.update(cx, |view, cx| view.render_active_list(width, &p, cx)),
                    None => div().into_any_element(),
                }
            });
        div()
            .id("active-threads-dots")
            .h_full()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.active_list.over_dots = *hovered;
                this.follow_pointer(cx);
            }))
            .child(popover)
            .into_any_element()
    }

    /// The pointer came over the dots or the drop-down, or left them: it opens the
    /// drop-down, which closes a moment after it left both, unless it was clicked open.
    fn follow_pointer(&mut self, cx: &mut Context<Self>) {
        let list = &mut self.active_list;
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
                        let list = &this.active_list;
                        if list.open == ListOpen::Hovered && !list.over_dots && !list.over_list {
                            this.active_list.close();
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
        let list = &mut self.active_list;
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
    fn render_active_list(&self, width: gpui_kit::Pixels, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let dots = self.dots(cx);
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
                    .id("close-idle")
                    .cursor_pointer()
                    .text_color(p.muted_foreground)
                    .hover(|d| d.text_color(p.foreground))
                    .claims_press()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.store.update(cx, |store, cx| store.close_idle(cx));
                    }))
                    .child("Close idle"),
            );
        v_flex()
            .id("active-threads-list")
            .w(width)
            .pb_1p5()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.active_list.over_list = *hovered;
                this.follow_pointer(cx);
            }))
            .child(header)
            .children(dots.into_iter().map(|dot| self.render_active_row(dot, p, cx)))
            .into_any_element()
    }

    /// The row of an active thread in the drop-down.
    fn render_active_row(&self, dot_of: ActiveDot, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let (open_id, close_id) = (dot_of.id.clone(), dot_of.id.clone());
        let word = dot_of.state.word().map(|word| match dot_of.state {
            DotState::Waiting => div()
                .flex_none()
                .px_1p5()
                .rounded(px(5.))
                .bg(p.warning_soft)
                .text_xs()
                .text_color(p.warning)
                .child(word)
                .into_any_element(),
            _ => div().flex_none().text_xs().text_color(p.faint_foreground).child(word).into_any_element(),
        });
        let close = div()
            .id(SharedString::from(format!("close-active-{}", dot_of.id)))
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
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.close_active(&close_id, cx);
            }));
        h_flex()
            .id(SharedString::from(format!("active-{}", dot_of.id)))
            .mx_1p5()
            .px_2()
            .py_1p5()
            .gap_2()
            .items_center()
            .rounded(px(7.))
            .cursor_pointer()
            .when(dot_of.state == DotState::Shown, |row| row.bg(p.selected))
            .hover(|d| d.bg(p.hover))
            .child(dot(dot_of.state, p))
            .child(div().flex_none().child(agent_logo(&dot_of.harness, px(16.), p)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .when(dot_of.state == DotState::Unread, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .child(dot_of.title),
            )
            .children(word)
            .child(close)
            .claims_press()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.active_list.close();
                this.open_listed(open_id.clone(), cx);
            }))
            .into_any_element()
    }

    /// Close the active thread `id`; when it is the one shown, the next active thread
    /// shows, else the list.
    pub(super) fn close_active(&mut self, id: &ThreadId, cx: &mut Context<Self>) {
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
                self.show_threads(cx);
            }
        }
    }
}

/// The dots of the active threads, at most so many, with how many more there are.
fn dots_label(dots: &[ActiveDot], p: &Palette) -> gpui_kit::Div {
    let states: Vec<DotState> = dots.iter().map(|dot| dot.state).collect();
    let shown = shown_dots(&states);
    let hidden = dots.len() - shown.len();
    h_flex()
        .gap(px(5.))
        .items_center()
        .children(shown.iter().map(|ix| dot(states[*ix], p)))
        .when(hidden > 0, |d| d.child(div().text_xs().child(format!("+{hidden}"))))
}
