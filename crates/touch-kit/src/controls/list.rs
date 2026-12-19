//! Grouped rows and tap targets shared by screens and sheets.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, StatefulInteractiveElement as _, Styled, TestSupportExt as _, Window, div,
};
use gpui_kit_material::components::Ripple;

use super::{GROUP_RADIUS, card};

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
    card(surface).children(lined)
}

/// `row`, the `ix`th of a group of `count`, rounded where the group is: the
/// group clips its rows to its square bounds only, so a row's fill (chosen,
/// pressed) would square the group's corners.
pub fn group_row(row: Div, ix: usize, count: usize) -> Div {
    row.when(ix == 0, |d| d.rounded_t(GROUP_RADIUS)).when(ix + 1 == count, |d| d.rounded_b(GROUP_RADIUS))
}

/// `content`, laid out and filled by its caller, as a row a finger taps: `id`,
/// at least `hit` tall, with a Material ripple in its foreground color.
pub fn pressable(id: impl Into<ElementId>, content: Div, hit: Pixels, ink: Hsla, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> AnyElement {
    let id = id.into();
    let row = content.id(id.clone()).min_h(hit).cursor_pointer().on_click(on_click).test_support();
    Ripple::new((id, "ripple"), row).ink(ink.into()).into_any_element()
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
