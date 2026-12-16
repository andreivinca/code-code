//! Elements measured in rems of their own size rather than the window's, so that
//! everything in them sized in rems (their text too) is larger or smaller.

use std::panic::Location;

use gpui_kit::*;

/// `child`, its rems `rem_size` each.
pub(super) fn with_rem_size(rem_size: Pixels, child: impl IntoElement) -> WithRemSize {
    WithRemSize { rem_size, child: child.into_any_element() }
}

/// An element measured in rems of its own size.
pub(super) struct WithRemSize {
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
