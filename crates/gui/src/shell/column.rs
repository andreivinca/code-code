//! What the panels of the window's left column share: each is as wide as the user
//! left it, and is resized by dragging the divider at its trailing edge.

use std::marker::PhantomData;

use gpui_kit::component::resizable::resize_handle;
use gpui_kit::*;

use super::{ChatPanel, LeadPanel, ProjectsPanel};

/// Dragged while resizing the panel `P`.
pub(super) struct ResizeDrag<P>(PhantomData<P>);

impl<P: 'static> Render for ResizeDrag<P> {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// A panel of the left column, in the order they show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnPanel {
    Lead,
    Projects,
    Chat,
}

impl ColumnPanel {
    /// The splitter on the panel's trailing edge, dragged to resize it. It straddles the
    /// edge, as the splitters of the resizable groups do, so its parent is positioned
    /// with its leading edge on the panel's trailing one, and spans the splitter's height.
    pub fn splitter(self) -> AnyElement {
        match self {
            Self::Lead => splitter::<LeadPanel>("lead-resize"),
            Self::Projects => splitter::<ProjectsPanel>("projects-resize"),
            Self::Chat => splitter::<ChatPanel>("chat-resize"),
        }
    }
}

/// The splitter that resizes the panel `P`, which follows the drag.
fn splitter<P: 'static>(id: &'static str) -> AnyElement {
    // The design system's divider, the same one the resizable panels use.
    resize_handle::<ResizeDrag<P>, ResizeDrag<P>>(id, Axis::Horizontal)
        .on_drag(ResizeDrag(PhantomData), |_, _, _, cx| cx.new(|_| ResizeDrag(PhantomData)))
        .into_any_element()
}

/// How wide the drag `event` of its divider makes the panel `P`, between `min` and `max`.
pub(super) fn dragged_width<P: 'static>(event: &DragMoveEvent<ResizeDrag<P>>, min: Pixels, max: Pixels) -> Pixels {
    (event.event.position.x - event.bounds.left()).clamp(min, max)
}
