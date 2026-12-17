//! The list of threads as a phone shows it, as Sabra2's "Action required"
//! (its `ActionGroup` and `ActionRow`): rounded groups of rows under a
//! heading, each row with its agent in a circle tinted by the thread's
//! state, its title, its state in that tint, and a chevron.

use super::{Listing, no_match, now_ms, row_title, short_duration};
use crate::brand::agent_logo;
use crate::press::ClaimsPress as _;
use crate::spinner::Spinner;
use crate::chat::ChatView;
use crate::theme::{Palette, relative_time};
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, Div, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, SharedString, StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use loft_protocol::{Thread, ThreadStatus};

/// Sabra2's spacing steps that the list uses.
const XS: Pixels = px(4.);
const SM: Pixels = px(8.);
const MD: Pixels = px(12.);
const LG: Pixels = px(16.);
const XL: Pixels = px(24.);

/// The least height of a row.
const ROW_HEIGHT: Pixels = px(56.);

/// The tinted circle a row starts with, and the agent's logo in it.
const ICON_CIRCLE: Pixels = px(36.);
const ICON_SIZE: Pixels = px(18.);

/// How much of its state's color fills a row's circle (Sabra2's alpha 0x1F).
const ICON_TINT: f32 = 0.12;

/// Where the line between two rows starts: under the titles, clear of the circles.
const HAIRLINE_INSET: Pixels = px(60.);

/// The sizes of a heading, of a row's title and state, and of what is under the title.
const HEADING_SIZE: Pixels = px(18.);
const TITLE_SIZE: Pixels = px(15.);
const DETAIL_SIZE: Pixels = px(13.);

/// The side of a row's chevron, and of its button that closes the thread.
const CHEVRON_SIZE: Pixels = px(16.);
const CLOSE_BUTTON: Pixels = px(32.);

/// How much of the muted color a chevron keeps (Sabra2's alpha 0x99).
const CHEVRON_OPACITY: f32 = 0.6;

impl ChatView {
    /// The list as a phone shows it: a group with the row that starts a new
    /// thread, then the active threads and the closed ones, each in a group
    /// under its heading when any is active.
    pub(super) fn phone_list(&self, listing: &Listing, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let mut page = v_flex().px(LG).pt(LG).pb(XL).gap(SM);
        if !listing.searching {
            page = page.child(group(vec![self.phone_new_thread_row(p, cx)], p));
        }
        if !listing.on_top.is_empty() {
            page = page.child(heading("Active", p)).child(self.phone_group(&listing.on_top, listing, p, cx));
            if !listing.rest.is_empty() {
                page = page.child(heading("Closed", p));
            }
        }
        if !listing.rest.is_empty() {
            page = page.child(self.phone_group(&listing.rest, listing, p, cx));
        }
        if listing.none_match() {
            page = page.child(no_match(p));
        }
        page.into_any_element()
    }

    /// The rows of `threads`, in one group.
    fn phone_group(&self, threads: &[&Thread], listing: &Listing, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let rows = threads.iter().enumerate().map(|(ix, thread)| self.phone_row(thread, (ix, threads.len()), listing, p, cx)).collect::<Vec<_>>();
        group(rows, p)
    }

    /// The row of `thread`: its agent in a circle tinted by its state, its
    /// title over its project, its state, a button that closes it when it is
    /// active, and a chevron; `(ix, count)`: where it is in its group.
    fn phone_row(&self, thread: &Thread, (ix, count): (usize, usize), listing: &Listing, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let id = thread.id.clone();
        let tone = tone(thread, p);
        let title = div().truncate().text_size(TITLE_SIZE).font_weight(FontWeight::MEDIUM).text_color(p.foreground).child(row_title(thread));
        let project = listing.project(thread).map(|project| div().truncate().text_size(DETAIL_SIZE).text_color(p.muted_foreground).child(project.name.clone()));
        let close = listing.is_active(thread).then(|| self.close_button(thread, p, cx));
        let content = h_flex()
            .pl(MD)
            .pr(SM)
            .py(SM)
            .gap(MD)
            .items_center()
            .when(listing.is_selected(thread), |d| d.bg(p.selected))
            .child(circle(tone).child(agent_logo(thread.harness.as_str(), ICON_SIZE, p)))
            .child(v_flex().flex_1().min_w_0().child(title).children(project))
            .child(div().flex_none().child(state(thread, tone, p)))
            .children(close)
            .child(Icon::new(IconName::ChevronRight).with_size(CHEVRON_SIZE).text_color(p.muted_foreground.opacity(CHEVRON_OPACITY)))
            .claims_press();
        let content = code_code_touch_kit::group_row(content, ix, count);
        code_code_touch_kit::pressable(
            SharedString::from(format!("thread-{}", thread.id)),
            content,
            ROW_HEIGHT,
            p.hover,
            cx.listener(move |this, _, _, cx| this.open_listed(id.clone(), cx)),
        )
    }

    /// The button of an active thread's row that closes the thread.
    fn close_button(&self, thread: &Thread, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let id = thread.id.clone();
        div()
            .id(SharedString::from(format!("close-thread-{}", thread.id)))
            .flex_none()
            .size(CLOSE_BUTTON)
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .text_color(p.muted_foreground)
            .active(|d| d.bg(p.hover))
            .child(Icon::new(IconName::Close).small())
            .claims_press()
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.close_active(&id, cx);
            }))
            .into_any_element()
    }

    /// The row that starts a new thread: a plus in the accent's circle.
    fn phone_new_thread_row(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let content = h_flex()
            .pl(MD)
            .pr(SM)
            .py(SM)
            .gap(MD)
            .items_center()
            .child(circle(p.accent).child(Icon::new(IconName::Plus).with_size(ICON_SIZE).text_color(p.accent)))
            .child(div().flex_1().text_size(TITLE_SIZE).font_weight(FontWeight::MEDIUM).text_color(p.accent).child("New thread"))
            .claims_press();
        let content = code_code_touch_kit::group_row(content, 0, 1);
        code_code_touch_kit::pressable("new-thread", content, ROW_HEIGHT, p.hover, cx.listener(|this, _, _, cx| this.start_new(cx)))
    }
}

/// The color of `thread`'s state: the accent while it works, the warning while
/// it waits for an approval, the danger after an error, muted otherwise.
fn tone(thread: &Thread, p: &Palette) -> Hsla {
    match thread.status {
        ThreadStatus::Running => p.accent,
        ThreadStatus::WaitingApproval => p.warning,
        ThreadStatus::Error => p.danger,
        _ => p.muted_foreground,
    }
}

/// What a row says of its thread's state, in `tone`, as Sabra2's rows show
/// their count: how long it has worked, that it waits for an approval, its
/// error, that it is a draft, or else when it last changed.
fn state(thread: &Thread, tone: Hsla, p: &Palette) -> AnyElement {
    let label = |text: String| div().text_size(TITLE_SIZE).font_weight(FontWeight::SEMIBOLD).text_color(tone).child(text);
    match thread.status {
        ThreadStatus::Running => h_flex()
            .gap(XS)
            .items_center()
            .child(Spinner::new().xsmall().color(tone))
            .child(label(short_duration(now_ms() - thread.updated_at_ms)))
            .into_any_element(),
        ThreadStatus::WaitingApproval => label("Approve".to_owned()).into_any_element(),
        ThreadStatus::Error => Icon::new(IconName::CircleAlert).with_size(ICON_SIZE).text_color(tone).into_any_element(),
        _ if !thread.is_started() => label("Draft".to_owned()).into_any_element(),
        _ => div().text_size(DETAIL_SIZE).text_color(p.muted_foreground).child(relative_time(thread.updated_at_ms)).into_any_element(),
    }
}

/// A row's round icon, its background tinted with `tone`.
fn circle(tone: Hsla) -> Div {
    div().size(ICON_CIRCLE).flex_none().flex().items_center().justify_center().rounded_full().bg(tone.opacity(ICON_TINT))
}

/// `rows` on one rounded surface, a line between each two from under the
/// titles: the chat's own background, lifted from the page the list is on.
fn group(rows: Vec<AnyElement>, p: &Palette) -> AnyElement {
    code_code_touch_kit::group(rows, p.background, p.border, HAIRLINE_INSET).into_any_element()
}

/// The heading of a group: its active threads, or its closed ones.
fn heading(label: &'static str, p: &Palette) -> AnyElement {
    div().px(XS).pt(LG).pb(XS).text_size(HEADING_SIZE).font_weight(FontWeight::SEMIBOLD).text_color(p.foreground).child(label).into_any_element()
}
