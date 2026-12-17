//! The controls a phone's screens share, the phone app's and the chat's
//! sheets alike, on gpui-kit. They take their colors from their callers, which
//! keep what they show and what tapping does. The layout helpers serve the
//! desktop's views as well.

mod rem_size;

pub use rem_size::{WithRemSize, with_rem_size};

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, StatefulInteractiveElement as _, Styled, TestSupportExt as _, Window, div,
    px,
};

/// The rounding of a group of rows, and of a surface that sits among groups.
pub const GROUP_RADIUS: Pixels = px(20.);

/// How far apart the buttons of a group stand, and how round the corners
/// between them are: the group's outer ends are round.
/// Both as a share of the buttons' height: 3 and 10 of a finger's 44, so a
/// shorter group keeps the same shape.
const GROUPED_BUTTON_GAP: f32 = 3. / 44.;
const GROUPED_BUTTON_INNER_RADIUS: f32 = 10. / 44.;

/// `buttons` standing together in a row, as a phone's top bar groups them
/// (Claude's app has its search and its menu so): each its own surface, a
/// gap apart, shaped by its caller with [`grouped_button`] for the same `height`.
pub fn button_group(buttons: impl IntoIterator<Item = AnyElement>, height: Pixels) -> Div {
    h_flex().flex_none().items_center().gap(height * GROUPED_BUTTON_GAP).children(buttons)
}

/// `button`, the `ix`th of a [`button_group`] of `count`, made `height` tall
/// and shaped for where it stands: round at the group's outer ends, its
/// corners only softened beside another button.
pub fn grouped_button<E: Styled>(button: E, ix: usize, count: usize, height: Pixels) -> E {
    let outer = height / 2.;
    let inner = height * GROUPED_BUTTON_INNER_RADIUS;
    let start = match ix {
        0 => outer,
        _ => inner,
    };
    let end = match ix + 1 == count {
        true => outer,
        false => inner,
    };
    button.h(height).rounded_tl(start).rounded_bl(start).rounded_tr(end).rounded_br(end)
}

/// `rows` on one rounded `surface`, a line in `separator` between each two,
/// starting `inset` from the surface's start (clear of the rows' icons).
pub fn group(rows: impl IntoIterator<Item = AnyElement>, surface: Hsla, separator: Hsla, inset: Pixels) -> Div {
    let mut lined = Vec::new();
    for row in rows {
        if !lined.is_empty() {
            lined.push(div().ml(inset).h_px().bg(separator).into_any_element());
        }
        lined.push(row);
    }
    v_flex().rounded(GROUP_RADIUS).bg(surface).overflow_hidden().children(lined)
}

/// `row`, the `ix`th of a group of `count`, rounded where the group is: the
/// group clips its rows to its square bounds only, so a row's fill (chosen,
/// pressed) would square the group's corners.
pub fn group_row(row: Div, ix: usize, count: usize) -> Div {
    row.when(ix == 0, |d| d.rounded_t(GROUP_RADIUS)).when(ix + 1 == count, |d| d.rounded_b(GROUP_RADIUS))
}

/// `content`, laid out and filled by its caller, as a row a finger taps: `id`,
/// at least `hit` tall, `pressed` behind it while held, doing `on_click`.
pub fn pressable(id: impl Into<ElementId>, content: Div, hit: Pixels, pressed: Hsla, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> AnyElement {
    content.id(id).min_h(hit).cursor_pointer().active(move |d| d.bg(pressed)).on_click(on_click).test_support().into_any_element()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{Context, IntoElement, Modifiers, ParentElement as _, Render, Styled as _, TestAppContext, Window, div, hsla, point, px};

    use super::pressable;

    /// A pressable row whose line of text is shorter than a finger.
    struct Row {
        taps: Rc<Cell<usize>>,
    }

    impl Render for Row {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let taps = self.taps.clone();
            let content = div().w(px(200.)).child("A label");
            div().child(pressable("row", content, px(44.), hsla(0., 0., 0.5, 1.), move |_, _, _| taps.set(taps.get() + 1)))
        }
    }

    #[gpui_kit::test]
    fn a_row_takes_taps_over_all_its_least_height(cx: &mut TestAppContext) {
        let taps = Rc::new(Cell::new(0));
        let (_, cx) = cx.add_window_view(|_, _| Row { taps: taps.clone() });
        cx.run_until_parked();
        let bounds = cx.update(|window, _| window.find("row").bounds());
        assert_eq!(bounds.size.height, px(44.));
        let near_its_bottom = point(bounds.left() + px(4.), bounds.bottom() - px(2.));
        cx.simulate_click(near_its_bottom, Modifiers::none());
        assert_eq!(taps.get(), 1);
    }
}
