//! What the phone's screens are made of: a header with a way back, rows to
//! tap in groups, cards of fields, notes, a bottom bar and the screen's frame,
//! measured as Sabra2's.

mod data;
mod forms;
mod navigation;
mod project;

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::component::{Icon, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, ClickEvent, Div, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled, TestSupportExt as _, Window, div, px};

use crate::phone::colors::Palette;

pub(super) use code_code_touch_kit::icon_segments;
pub(super) use self::data::item_icon;
pub(super) use self::forms::{action, actions, card, choice, code, field, group_label, main_button, switch_field};
pub(super) use self::navigation::{app_bar, back, colored_button, count_badge, header, header_button, header_row, drawn_action, icon_action, round_button};
pub(super) use self::project::{disclosure, folder_icon, tile, tree, tree_row};

/// Sabra2's spacing scale (its `SabraSpacing`): every padding and gap of the
/// phone's screens is one of these steps.
const XS: Pixels = px(4.);
const SM: Pixels = px(8.);
const MD: Pixels = px(12.);
const LG: Pixels = px(16.);
const XL: Pixels = px(24.);

/// The size of a row's title (Sabra2's `titleSmall`) and of what is beside
/// and under it (its `bodyCompact`).
const ROW_TITLE_SIZE: Pixels = px(15.);
const ROW_DETAIL_SIZE: Pixels = px(13.);

/// The rounding of the small surfaces (a switch, a block of code); a group of
/// rows (Sabra2's grouped list) and a card of fields take touch-kit's.
const CARD_RADIUS: Pixels = px(12.);

/// The tinted circle a row starts with, and the icon in it.
const ROW_ICON_CIRCLE: Pixels = px(36.);
const ROW_ICON_SIZE: Pixels = px(18.);

/// The size of the icon in a round action (Material's extra-small icon
/// button's), and of the icons beside them: a machine's on its band, a
/// project's in its tile.
pub(super) const ICON_SIZE: Pixels = px(20.);

/// Where the line between a group's rows starts: under the text, clear of the icon.
const HAIRLINE_INSET: Pixels = px(62.);

/// How far above the bottom of the screen a toast floats.
const TOAST_BOTTOM: Pixels = px(48.);

/// A screen: its header above what it shows, which scrolls up and down only:
/// a finger's sideways swipe doesn't move it.
pub(super) fn screen(id: &'static str, header: impl IntoElement, body: impl IntoElement) -> Div {
    v_flex().size_full().child(header).child(div().id(id).flex_1().min_h_0().overflow_y_scroll().restrict_scroll_to_axis().child(body))
}

/// A [`screen`] of a list kept at `scroll`: it comes back where it was left once the screens
/// above it are gone, and a bar beside it shows how much more there is.
pub(super) fn list_screen(id: &'static str, header: impl IntoElement, body: impl IntoElement, scroll: &ScrollHandle) -> Div {
    let list = div().id(id).size_full().overflow_y_scroll().track_scroll(scroll).restrict_scroll_to_axis().child(body);
    let bar = Scrollbar::vertical(scroll).mode(ScrollbarMode::Always);
    v_flex().size_full().child(header).child(div().relative().flex_1().min_h_0().child(list).child(bar))
}

/// A row of a group, `id`, its `icon` in a tinted circle, saying `title`
/// with `detail` beside it in `detail_color`, doing `on_click` when tapped.
pub(super) fn row(
    id: impl Into<ElementId>,
    icon: IconName,
    title: impl Into<SharedString>,
    (detail, detail_color): (impl Into<SharedString>, Hsla),
    p: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let circle = div().size(ROW_ICON_CIRCLE).flex_none().flex().items_center().justify_center().rounded_full().bg(p.info.opacity(0.15)).child(Icon::new(icon).with_size(ROW_ICON_SIZE).text_color(p.info));
    row_with_icon(id, circle, title, (detail, detail_color), p, on_click)
}

pub(super) fn row_with_icon(
    id: impl Into<ElementId>,
    icon: Div,
    title: impl Into<SharedString>,
    (detail, detail_color): (impl Into<SharedString>, Hsla),
    p: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let content = h_flex()
        .px(LG)
        .py(MD)
        .gap(MD)
        .items_center()
        .child(icon)
        .child(div().flex_1().min_w_0().truncate().text_size(ROW_TITLE_SIZE).font_weight(FontWeight::MEDIUM).child(title.into()))
        .child(self::detail(detail, detail_color).flex_none());
    code_code_touch_kit::pressable(id, content, p.touch, p.foreground, on_click)
}

/// What a row says beside its title, in `color`.
pub(super) fn detail(text: impl Into<SharedString>, color: Hsla) -> Div {
    div().text_size(ROW_DETAIL_SIZE).text_color(color).child(text.into())
}

/// `rows` on one rounded surface, a line between each two, as Sabra2's
/// grouped lists show them.
pub(super) fn group(rows: impl IntoIterator<Item = AnyElement>, p: &Palette) -> Div {
    code_code_touch_kit::group(rows, p.elevated, p.border, HAIRLINE_INSET)
}

/// A page of groups, one under the other, clear of the screen's sides.
pub(super) fn page() -> Div {
    page_blocks().px(LG).pt(SM).pb(XL)
}

/// Groups one under the other, as far apart as on a page.
pub(super) fn page_blocks() -> Div {
    v_flex().gap(XL)
}

/// A note under a group, saying `text`.
pub(super) fn footnote(text: impl Into<SharedString>, p: &Palette) -> Div {
    div().px(LG).pt(SM).text_size(ROW_DETAIL_SIZE).text_color(p.muted_foreground).child(text.into())
}

/// A section's title, above its rows (Sabra2's group label).
pub(super) fn section(title: impl Into<SharedString>, p: &Palette) -> Div {
    div().px(XS).pt(LG).pb(SM).text_size(ROW_TITLE_SIZE).font_semibold().text_color(p.foreground).child(title.into())
}

/// A note in `color`, saying `text`.
pub(super) fn note(text: impl Into<SharedString>, color: Hsla, p: &Palette) -> Div {
    div().px(p.gutter).py(SM).text_size(ROW_DETAIL_SIZE).text_color(color).child(text.into())
}

/// A short message, `id`, floating over the bottom of the screen, as the
/// phone's own toasts do, clear of the `covered` bottom the system draws over.
pub(super) fn toast(id: &'static str, text: impl Into<SharedString>, covered: Pixels, p: &Palette) -> Div {
    let message = code_code_touch_kit::floating(div().id(id).px(LG).py(SM).rounded_full(), p.elevated).text_sm().text_color(p.foreground).child(text.into()).test_support();
    h_flex().absolute().left_0().right_0().bottom(covered + TOAST_BOTTOM).justify_center().child(message)
}

/// Let the rows share their natural width and scroll together within a vertical page.
pub(super) fn sideways(id: &'static str, rows: Div) -> impl IntoElement {
    h_flex().id(id).w_full().overflow_x_scroll().restrict_scroll_to_axis().child(rows.flex_none().min_w_full())
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Context, InteractiveElement as _, IntoElement, Modifiers, ParentElement as _, Pixels, Point, Render, ScrollDelta, ScrollEvent, ScrollSource, Styled as _, TestAppContext, TouchPhase, VisualTestContext, Window, div, point, px};

    use super::screen;

    /// A screen whose body is taller than the window.
    struct Tall;

    impl Render for Tall {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            screen("tall", div(), super::sideways("wide", div().h(px(4000.)).whitespace_nowrap().debug_selector(|| "body".into()).child("A long line ".repeat(500))))
        }
    }

    /// A finger's swipe over the screen, moving it by `delta`.
    fn swipe(delta: Point<Pixels>, cx: &mut VisualTestContext) {
        let at = point(px(100.), px(100.));
        cx.simulate_event(ScrollEvent { position: at, delta: ScrollDelta::Pixels(delta), modifiers: Modifiers::none(), touch_phase: TouchPhase::Moved, source: ScrollSource::Touch });
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn a_sideways_swipe_does_not_scroll_a_screen_up_or_down(cx: &mut TestAppContext) {
        let (_, cx) = cx.add_window_view(|_, _| Tall);
        cx.run_until_parked();
        let before = cx.debug_bounds("body").unwrap();
        swipe(point(px(-200.), px(0.)), cx);
        assert_eq!(cx.debug_bounds("body").unwrap().top(), before.top());
        assert!(cx.debug_bounds("body").unwrap().left() < before.left());
        swipe(point(px(0.), px(-200.)), cx);
        assert!(cx.debug_bounds("body").unwrap().top() < before.top());
    }
}
