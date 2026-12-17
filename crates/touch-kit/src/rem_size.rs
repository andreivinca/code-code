//! Elements measured in rems of their own size rather than the window's, so that
//! everything in them sized in rems (their text too) is larger or smaller.

use std::panic::Location;

use gpui_kit::*;

/// `child`, its rems `rem_size` each.
pub fn with_rem_size(rem_size: Pixels, child: impl IntoElement) -> WithRemSize {
    WithRemSize { rem_size, child: child.into_any_element() }
}

/// An element measured in rems of its own size.
pub struct WithRemSize {
    rem_size: Pixels,
    child: AnyElement,
}

impl Element for WithRemSize {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let layout = window.with_rem_size(Some(self.rem_size), |window| self.child.request_layout(window, cx));
        (layout, ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        window.with_rem_size(Some(self.rem_size), |window| self.child.prepaint(window, cx));
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        window.with_rem_size(Some(self.rem_size), |window| self.child.paint(window, cx));
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{Context, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, Styled as _, TestAppContext, TestSupportExt as _, VisualTestContext, Window, canvas, div, px, rems};

    use super::with_rem_size;

    /// A square a rem wide inside the wrapper, another outside it, and what
    /// the wrapper's content sees as the rem size while it prepaints and paints.
    struct Wrapped {
        rem_size: Pixels,
        prepainted: Rc<Cell<Option<Pixels>>>,
        painted: Rc<Cell<Option<Pixels>>>,
    }

    impl Render for Wrapped {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let (prepainted, painted) = (self.prepainted.clone(), self.painted.clone());
            let seen = canvas(move |_, window, _| prepainted.set(Some(window.rem_size())), move |_, _, window, _| painted.set(Some(window.rem_size()))).size_full();
            let inside = div().id("inside").w(rems(1.)).h(rems(1.)).child(seen).test_support();
            let outside = div().id("outside").w(rems(1.)).h(rems(1.)).test_support();
            div().child(with_rem_size(self.rem_size, inside)).child(outside)
        }
    }

    #[gpui_kit::test]
    fn only_what_is_wrapped_takes_its_rem_size(cx: &mut TestAppContext) {
        for rem_size in [px(19.), px(13.)] {
            let (prepainted, painted) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(None)));
            let wrapped = Wrapped { rem_size, prepainted: prepainted.clone(), painted: painted.clone() };
            let (_, cx) = cx.add_window_view(|_, _| wrapped);
            cx.run_until_parked();
            let window_rem = cx.update(|window, _| window.rem_size());
            let width = |id: &'static str, cx: &mut VisualTestContext| cx.update(|window, _| window.find(id).bounds().size.width);
            assert_eq!(width("inside", cx), rem_size);
            assert_eq!(width("outside", cx), window_rem);
            assert_eq!(prepainted.get(), Some(rem_size));
            assert_eq!(painted.get(), Some(rem_size));
        }
    }
}
