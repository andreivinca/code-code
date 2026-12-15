//! The thread switch at the start of a thread's header: one grouped button whose parts
//! go back to the list of threads, show the active threads (one dot each, opening a
//! drop-down of them to switch to or close) and start a new thread.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use loft_protocol::{Thread, ThreadId, ThreadStatus};

use super::ChatView;
use super::threads::row_title;
use crate::active::ActiveThread;
use crate::brand::agent_logo;
use crate::press::ClaimsPress as _;
use crate::theme::{GHOST_HOVER_OPACITY, Palette};

/// The most dots the switch shows; the others are counted after them.
const MOST_DOTS: usize = 6;

/// The height of the switch, as the header's other buttons.
const SWITCH_HEIGHT: gpui_kit::Pixels = px(28.);

/// What the dot of an active thread says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DotState {
    /// It is the thread shown.
    Shown,
    /// It waits for the user (an approval, an answer).
    Waiting,
    Working,
    /// It finished working while another thread showed.
    Unread,
    Idle,
}

impl DotState {
    fn of(active: &ActiveThread, thread: &Thread, shown: Option<&ThreadId>) -> Self {
        if shown == Some(&thread.id) {
            return DotState::Shown;
        }
        match thread.status {
            ThreadStatus::WaitingApproval => DotState::Waiting,
            ThreadStatus::Running => DotState::Working,
            _ if active.unread => DotState::Unread,
            _ => DotState::Idle,
        }
    }

    /// What the drop-down says of it after its title.
    fn word(self) -> Option<&'static str> {
        match self {
            DotState::Shown | DotState::Idle => None,
            DotState::Waiting => Some("Approve"),
            DotState::Working => Some("working"),
            DotState::Unread => Some("unread"),
        }
    }
}

/// An active thread as the switch shows it.
struct Dot {
    id: ThreadId,
    harness: String,
    title: String,
    state: DotState,
}

/// Which of `states` show a dot, in their order: at most [`MOST_DOTS`], the idle ones
/// left out first.
fn shown_dots(states: &[DotState]) -> Vec<usize> {
    let busy = states.iter().filter(|state| **state != DotState::Idle).count();
    let mut idle_room = MOST_DOTS.saturating_sub(busy);
    let mut shown = Vec::new();
    for (ix, state) in states.iter().enumerate() {
        if *state != DotState::Idle {
            shown.push(ix);
        } else if idle_room > 0 {
            idle_room -= 1;
            shown.push(ix);
        }
    }
    shown.truncate(MOST_DOTS);
    shown
}

/// "4 active threads · 1 waits for you · 2 working": what the dots stand for.
fn summary(states: &[DotState]) -> String {
    let count = |wanted: DotState| states.iter().filter(|state| **state == wanted).count();
    let mut parts = vec![match states.len() {
        1 => "1 active thread".to_string(),
        n => format!("{n} active threads"),
    }];
    match count(DotState::Waiting) {
        0 => {}
        1 => parts.push("1 waits for you".to_string()),
        n => parts.push(format!("{n} wait for you")),
    }
    if count(DotState::Working) > 0 {
        parts.push(format!("{} working", count(DotState::Working)));
    }
    if count(DotState::Unread) > 0 {
        parts.push(format!("{} unread", count(DotState::Unread)));
    }
    parts.join(" · ")
}

/// The dot of a thread in `state`.
fn dot(state: DotState, p: &Palette) -> AnyElement {
    let dot = div().flex_none().size(px(8.)).rounded_full();
    match state {
        DotState::Shown => dot.bg(p.foreground).into_any_element(),
        DotState::Waiting => dot.bg(p.warning).into_any_element(),
        DotState::Working => crate::items::pulsing_dot(8., p),
        DotState::Unread => dot.bg(p.info).into_any_element(),
        DotState::Idle => dot.border_1().border_color(p.muted_foreground).into_any_element(),
    }
}

impl ChatView {
    /// The active threads as the switch shows them, in the order they became active.
    fn dots(&self, cx: &gpui_kit::App) -> Vec<Dot> {
        let store = self.store.read(cx);
        let shown = store.selected.as_ref();
        store
            .active_threads()
            .into_iter()
            .map(|(active, thread)| Dot {
                id: thread.id.clone(),
                harness: thread.harness.as_str().to_string(),
                title: row_title(thread),
                state: DotState::of(&active, thread, shown),
            })
            .collect()
    }

    /// The thread switch: back to the list, the active threads' dots, a new thread.
    pub(super) fn render_thread_switch(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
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
        let divider = || div().flex_none().w_px().h(px(16.)).bg(p.accent_foreground.opacity(0.15));
        let dots = self.dots(cx);
        h_flex()
            .flex_none()
            .h(SWITCH_HEIGHT)
            .items_center()
            .rounded(px(8.))
            .bg(fill)
            .text_color(p.accent_foreground)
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
                    .on_click(cx.listener(|this, _, _, cx| this.show_threads(cx))),
            )
            .child(divider())
            .when(!dots.is_empty(), |switch| switch.child(self.render_dots(dots, p, cx)).child(divider()))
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

    /// The dots of the active threads, which open the drop-down of them.
    fn render_dots(&self, dots: Vec<Dot>, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let states: Vec<DotState> = dots.iter().map(|dot| dot.state).collect();
        let shown = shown_dots(&states);
        let hidden = dots.len() - shown.len();
        let trigger = Button::new("active-threads")
            .custom(p.ghost.foreground(p.accent_foreground))
            .small()
            .rounded(px(0.))
            .h(SWITCH_HEIGHT)
            .px(px(9.))
            .tooltip(summary(&states))
            .child(
                h_flex()
                    .gap(px(5.))
                    .items_center()
                    .children(shown.iter().map(|ix| dot(states[*ix], p)))
                    .when(hidden > 0, |d| d.child(div().text_xs().child(format!("+{hidden}")))),
            );
        let view = cx.entity().downgrade();
        Popover::new("active-threads-popover")
            .anchor(gpui_kit::Anchor::TopLeft)
            .p_0()
            .open(self.active_open)
            .on_open_change(cx.listener(|this, open: &bool, _, cx| {
                this.active_open = *open;
                cx.notify();
            }))
            .trigger(trigger)
            .content(move |_, _, cx| {
                let p = Palette::of(cx);
                match view.upgrade() {
                    Some(view) => view.update(cx, |view, cx| view.render_active_list(&p, cx)),
                    None => div().into_any_element(),
                }
            })
            .into_any_element()
    }

    /// The drop-down of the active threads: each with its dot, agent, title and state,
    /// opened by a click and closed by its ×.
    fn render_active_list(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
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
            .w(px(400.))
            .pb_1p5()
            .child(header)
            .children(dots.into_iter().map(|dot| self.render_active_row(dot, p, cx)))
            .into_any_element()
    }

    /// The row of an active thread in the drop-down.
    fn render_active_row(&self, dot_of: Dot, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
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
                this.active_open = false;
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
                self.active_open = false;
                self.show_threads(cx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_idle_dots_are_left_out_first() {
        use DotState::*;
        let states = [Idle, Shown, Idle, Working, Idle, Waiting, Idle, Unread, Idle];
        assert_eq!(shown_dots(&states), vec![0, 1, 2, 3, 5, 7]);
    }

    #[test]
    fn the_summary_counts_what_matters() {
        use DotState::*;
        assert_eq!(summary(&[Shown, Waiting, Working, Idle]), "4 active threads · 1 waits for you · 1 working");
        assert_eq!(summary(&[Shown]), "1 active thread");
    }
}
