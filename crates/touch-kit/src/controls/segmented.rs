//! Equal-width choices with a sliding selection behind the tap targets.

use std::time::Duration;

use gpui_kit::base::motion::{Transition, transition};
use gpui_kit::component::h_flex;
use gpui_kit::{
    App, ClickEvent, Div, ElementId, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, RenderOnce, Stateful,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div, px, relative,
};

const SLIDE: Duration = Duration::from_millis(180);

/// One choice. The caller owns the selection and supplies the icon or label.
pub struct Segment {
    selected: bool,
    button: Stateful<Div>,
}

impl Segment {
    pub fn new(
        id: impl Into<ElementId>,
        selected: bool,
        content: Div,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        let button = content.id(id).flex_1().min_w_0().cursor_pointer().on_click(on_click);
        Self { selected, button }
    }
}

/// Fills the available width. Give each control a stable ID across renders.
/// The indicator follows changes to the selected segment, including reversals.
#[derive(IntoElement)]
pub struct Segmented {
    id: ElementId,
    items: Vec<Segment>,
    ink: Hsla,
    radius: Pixels,
    inset: Pixels,
}

impl Segmented {
    pub fn new(id: impl Into<ElementId>, items: impl IntoIterator<Item = Segment>, ink: Hsla, radius: Pixels) -> Self {
        Self { id: id.into(), items: items.into_iter().collect(), ink, radius, inset: px(0.) }
    }

    /// Shrink the highlight while keeping the entire segment tappable.
    pub fn inset(mut self, inset: Pixels) -> Self {
        self.inset = inset;
        self
    }
}

impl RenderOnce for Segmented {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut row = h_flex().relative().w_full();
        if let Some(index) = self.items.iter().position(|item| item.selected) {
            let width = 1. / self.items.len() as f32;
            let left = transition(self.id, index as f32 * width, Transition::new(SLIDE), window, cx);
            let fill = div().size_full().rounded(self.radius).bg(self.ink.opacity(0.12));
            #[cfg(test)]
            let fill = fill.id("selection").test_support();
            let indicator = div().absolute().top_0().left(relative(left)).w(relative(width)).h_full().p(self.inset).child(fill);
            row = row.child(indicator);
        }
        let pressed = self.ink.opacity(0.09);
        row.children(
            self.items
                .into_iter()
                .map(|item| item.button.rounded(self.radius + self.inset).active(move |style| style.bg(pressed)).test_support()),
        )
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{Context, Modifiers, Render, TestAppContext, point, white};

    use super::*;

    struct Choices(usize);

    impl Render for Choices {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let items = ["first", "second"].into_iter().enumerate().map(|(index, id)| {
                Segment::new(
                    id,
                    index == self.0,
                    div().h(px(44.)),
                    cx.listener(move |this, _, _, cx| {
                        this.0 = index;
                        cx.notify();
                    }),
                )
            });
            div().w(px(88.)).child(Segmented::new("choices", items, white(), px(8.)).inset(px(4.)))
        }
    }

    #[gpui_kit::test]
    fn only_the_highlight_moves(cx: &mut TestAppContext) {
        let (_, cx) = cx.add_window_view(|_, _| Choices(0));
        cx.run_until_parked();
        let initial = cx.update(|window, _| window.find("selection").bounds());
        assert_eq!(initial.left(), px(4.));
        assert_eq!(initial.size.width, px(36.));
        let second = cx.update(|window, _| window.find("second").bounds());
        assert_eq!(second.size, gpui_kit::size(px(44.), px(44.)));
        cx.simulate_click(point(second.right() - px(1.), second.bottom() - px(1.)), Modifiers::none());
        cx.run_until_parked();
        cx.executor().advance_clock(SLIDE / 2);
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let middle = cx.update(|window, _| window.find("selection").bounds()).left();
        assert!(middle > initial.left() && middle < second.left() + px(4.), "middle {middle:?}");
        assert_eq!(cx.update(|window, _| window.find("second").bounds()), second);
        cx.executor().advance_clock(SLIDE);
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        assert_eq!(cx.update(|window, _| window.find("selection").bounds()).left(), second.left() + px(4.));
    }

    #[gpui_kit::test]
    fn reduced_motion_selects_immediately(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let (_, cx) = cx.add_window_view(|_, _| Choices(1));
        cx.run_until_parked();
        assert_eq!(cx.update(|window, _| window.find("selection").bounds()).left(), px(48.));
        cx.simulate_click(point(px(22.), px(22.)), Modifiers::none());
        cx.run_until_parked();
        assert_eq!(cx.update(|window, _| window.find("selection").bounds()).left(), px(4.));
    }
}
