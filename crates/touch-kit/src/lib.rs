//! The controls a phone's screens share, the phone app's and the chat's
//! sheets alike, on gpui-kit. They take their colors from their callers, which
//! keep what they show and what tapping does. The layout helpers serve the
//! desktop's views as well.

mod rem_size;

pub use rem_size::{WithRemSize, with_rem_size};

use gpui_kit::component::v_flex;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
    px,
};

/// The rounding of a group of rows, and of a surface that sits among groups.
pub const GROUP_RADIUS: Pixels = px(20.);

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

/// `content`, laid out and filled by its caller, as a row a finger taps: `id`,
/// at least `hit` tall, `pressed` behind it while held, doing `on_click`.
pub fn pressable(id: impl Into<ElementId>, content: Div, hit: Pixels, pressed: Hsla, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> AnyElement {
    content.id(id).min_h(hit).cursor_pointer().active(move |d| d.bg(pressed)).on_click(on_click).test_support().into_any_element()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::{Context, InteractiveElement as _, IntoElement, Modifiers, ParentElement as _, Render, Styled as _, TestAppContext, Window, div, hsla, point, px};

    use super::pressable;

    /// A pressable row whose line of text is shorter than a finger.
    struct Row {
        taps: Rc<Cell<usize>>,
    }

    impl Render for Row {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let taps = self.taps.clone();
            let content = div().w(px(200.)).debug_selector(|| "row".into()).child("A label");
            div().child(pressable("row", content, px(44.), hsla(0., 0., 0.5, 1.), move |_, _, _| taps.set(taps.get() + 1)))
        }
    }

    #[gpui_kit::test]
    fn a_row_takes_taps_over_all_its_least_height(cx: &mut TestAppContext) {
        let taps = Rc::new(Cell::new(0));
        let (_, cx) = cx.add_window_view(|_, _| Row { taps: taps.clone() });
        cx.run_until_parked();
        let bounds = cx.debug_bounds("row").unwrap();
        assert_eq!(bounds.size.height, px(44.));
        let near_its_bottom = point(bounds.left() + px(4.), bounds.bottom() - px(2.));
        cx.simulate_click(near_its_bottom, Modifiers::none());
        assert_eq!(taps.get(), 1);
    }
}
