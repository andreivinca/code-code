//! The list of threads as a phone shows it, as Sabra2's "Action required"
//! (its `ActionGroup` and `ActionRow`): rounded groups of rows under a
//! heading, each row with the thread's dot, its agent's logo, its title, how
//! many files it changed and its state in that state's color.

use super::{Family, Listing, families, no_match, now_ms, row_title, short_duration, started_by};
use crate::active::{DOT_SIZE, dot};
use crate::brand::agent_logo;
use crate::press::ClaimsPress as _;
use crate::renaming::{ThreadMenu as _, ThreadRename};
use crate::spinner::Spinner;
use crate::chat::ChatView;
use crate::theme::{Palette, relative_time};
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, Div, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div, px,
};
use code_code_touch_kit::{BRANCH_LINE, Branch, tree};
use loft_protocol::{Thread, ThreadStatus};

/// Sabra2's spacing steps that the list uses.
const XS: Pixels = px(4.);
const SM: Pixels = px(8.);
const MD: Pixels = px(12.);
const LG: Pixels = px(16.);
const XL: Pixels = px(24.);

/// The least height of a row.
const ROW_HEIGHT: Pixels = px(56.);

/// The width of what a thread's row starts with: its dot, or the clock of a closed one.
const MARK_WIDTH: Pixels = px(16.);

/// The agent's logo before a thread's title.
const LOGO_SIZE: Pixels = px(16.);

/// The tinted circle of the row that starts a thread, and the icon in it.
const ICON_CIRCLE: Pixels = px(36.);
const ICON_SIZE: Pixels = px(18.);

/// How much of its color fills that circle (Sabra2's alpha 0x1F).
const ICON_TINT: f32 = 0.12;

/// Where the line between two rows starts: under the logos, clear of the dots.
const HAIRLINE_INSET: Pixels = px(40.);

/// Where the line above a row on a branch starts in it: under the logo of the row above.
const BRANCH_HAIRLINE_INSET: Pixels = px(5.);

/// How thick that line is.
const HAIRLINE: Pixels = px(1.);

/// The space between a thread's dot and the line to the threads it started.
const DOT_CLEARANCE: Pixels = px(4.);

/// The sizes of a heading, of a row's title and state, and of what is under the title.
const HEADING_SIZE: Pixels = px(18.);
const TITLE_SIZE: Pixels = px(15.);
const DETAIL_SIZE: Pixels = px(13.);

/// The side of a row's button that closes the thread.
const CLOSE_BUTTON: Pixels = px(32.);

impl ChatView {
    /// The list as a phone shows it: a group with the row that starts a new
    /// thread, then the active threads and the closed ones, each in a group
    /// under its heading when any is active. An active thread another one
    /// started is on a branch under it.
    pub(super) fn phone_list(&self, listing: &Listing, p: &Palette, cx: &Context<Self>) -> AnyElement {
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
        if listing.has_more {
            page = page.child(self.next_page(cx));
        }
        if listing.none_match() {
            page = page.child(no_match(p));
        }
        page.into_any_element()
    }

    /// What ends a list with more to show: it adds the next page once it is less than a
    /// screen away.
    fn next_page(&self, cx: &Context<Self>) -> AnyElement {
        let view = cx.entity().downgrade();
        gpui_kit::canvas(
            move |end, window, cx| {
                let visible = window.content_mask().bounds;
                if end.top() < visible.bottom() + visible.size.height {
                    let view = view.clone();
                    cx.defer(move |cx| {
                        let _ = view.update(cx, |view, cx| view.list_more(cx));
                    });
                }
            },
            |_, _, _, _| {},
        )
        .h(HAIRLINE)
        .into_any_element()
    }

    /// The rows of `threads`, in one group.
    fn phone_group(&self, threads: &[&Thread], listing: &Listing, p: &Palette, cx: &Context<Self>) -> AnyElement {
        let families = families(threads.to_vec(), |thread| (&thread.id, started_by(thread)));
        let rows = families.iter().enumerate().map(|(ix, family)| self.phone_family(family, (ix, families.len()), listing, p, cx)).collect();
        group(rows, p)
    }

    /// The row of a thread over those of the threads it started, on branches with a line above
    /// each; `(ix, count)`: where they are in their group.
    fn phone_family(&self, family: &Family<&Thread>, (ix, count): (usize, usize), listing: &Listing, p: &Palette, cx: &Context<Self>) -> AnyElement {
        if family.children.is_empty() {
            return self.phone_row(family.row, (ix, count), listing, p, cx);
        }
        // Its branches come between its row and the group's end.
        let row = self.phone_row(family.row, (ix, count + 1), listing, p, cx);
        let branches = family.children.iter().map(|child| {
            let hairline = div().ml(BRANCH_HAIRLINE_INSET).h(HAIRLINE).bg(p.border);
            let content = v_flex().child(hairline).child(self.phone_family(child, (0, 1), listing, p, cx)).into_any_element();
            // The branch goes to the middle of the row, below the hairline.
            Branch { content, row_height: ROW_HEIGHT + 2. * HAIRLINE }
        }).collect();
        let line_inset = MD + (MARK_WIDTH - BRANCH_LINE) / 2.;
        let rise = (ROW_HEIGHT - px(DOT_SIZE)) / 2. - DOT_CLEARANCE;
        v_flex().child(row).child(tree(branches, rise, p.background, p.muted_foreground).ml(line_inset)).into_any_element()
    }

    /// The row of `thread`: its dot, or a clock when it is closed, its agent's logo, its
    /// title, how many files it changed, its state, and a
    /// button that closes it when it is active; `(ix, count)`: where it is in
    /// its group.
    fn phone_row(&self, thread: &Thread, (ix, count): (usize, usize), listing: &Listing, p: &Palette, cx: &Context<Self>) -> AnyElement {
        let id = thread.id.clone();
        let tone = tone(thread, p);
        let title = div().truncate().text_size(TITLE_SIZE).font_weight(FontWeight::MEDIUM).text_color(p.foreground).child(row_title(thread).to_owned());
        let changes = self.changes_mark(thread, p).map(|mark| mark.text_size(DETAIL_SIZE).test_support());
        let state_dot = listing.dot(thread);
        let close = state_dot.map(|_| self.close_button(thread, p, cx));
        let mark = match state_dot {
            Some(state) => dot(state, p),
            None => Icon::new(IconName::Clock).with_size(MARK_WIDTH).text_color(p.muted_foreground).into_any_element(),
        };
        let content = h_flex()
            .pl(MD)
            .pr(SM)
            .py(SM)
            .gap(MD)
            .items_center()
            .child(h_flex().flex_none().w(MARK_WIDTH).justify_center().child(mark))
            .child(h_flex().flex_1().min_w_0().gap(SM)
                .children(agent_logo(thread.harness.as_str(), LOGO_SIZE, p))
                .child(div().flex_1().min_w_0().child(title)))
            .children(changes)
            .child(div().flex_none().child(state(thread, tone, p)))
            .children(close)
            .claims_press();
        let content = code_code_touch_kit::group_row(content, ix, count);
        let rename = ThreadRename::new(self.store.clone(), thread.id.clone());
        let row = code_code_touch_kit::pressable(
            SharedString::from(format!("thread-{}", thread.id)),
            content,
            ROW_HEIGHT,
            p.foreground,
            cx.listener(move |this, _, _, cx| this.open_listed(id.clone(), cx)),
        );
        div().id(SharedString::from(format!("thread-menu-{}", thread.id))).child(row).thread_menu(row_title(thread), p.phone, move |window, cx| rename.clone().ask(window, cx))
    }

    /// The button of an active thread's row that closes the thread.
    fn close_button(&self, thread: &Thread, p: &Palette, cx: &Context<Self>) -> AnyElement {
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
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.close_active(&id, window, cx);
            }))
            .into_any_element()
    }

    /// The row that starts a new thread: a plus in the accent's circle.
    fn phone_new_thread_row(&self, p: &Palette, cx: &Context<Self>) -> AnyElement {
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
        code_code_touch_kit::pressable("new-thread", content, ROW_HEIGHT, p.foreground, cx.listener(|this, _, _, cx| this.start_new(cx)))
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

/// A round icon, its background tinted with `tone`.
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
