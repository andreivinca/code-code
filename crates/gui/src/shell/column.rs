//! What the panels of the window's left column share: each is as wide as the user
//! left it, and is resized by dragging the divider at its trailing edge.

use std::marker::PhantomData;

use gpui_kit::component::resizable::{HandleEdge, ResizeHandle, resize_handle};
use gpui_kit::*;

/// Dragged while resizing the panel `P`.
pub(super) struct ResizeDrag<P>(PhantomData<P>);

impl<P: 'static> Render for ResizeDrag<P> {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// The divider at the trailing edge of the panel `P`, dragged to resize it.
pub(super) fn divider<P: 'static>(id: impl Into<ElementId>) -> ResizeHandle<ResizeDrag<P>, ResizeDrag<P>> {
    // The design system's divider, the same one the resizable panels use.
    resize_handle::<ResizeDrag<P>, ResizeDrag<P>>(id, Axis::Horizontal)
        .inside(HandleEdge::Trailing)
        .on_drag(ResizeDrag(PhantomData), |_, _, _, cx| cx.new(|_| ResizeDrag(PhantomData)))
}

/// How wide the drag `event` of its divider makes the panel `P`, between `min` and `max`.
pub(super) fn dragged_width<P: 'static>(event: &DragMoveEvent<ResizeDrag<P>>, min: Pixels, max: Pixels) -> Pixels {
    (event.event.position.x - event.bounds.left()).clamp(min, max)
}
