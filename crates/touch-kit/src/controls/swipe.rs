//! Finger tracking and Material settling motion for banners and bottom sheets.

use gpui_kit::{
    App, Div, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, ScrollDelta, ScrollSource, Styled as _,
    TouchPhase, Window, div, px,
};
use gpui_kit_material::motion::{MotionToken, TokenTransitionState};

const DISMISS_DISTANCE: Pixels = px(24.);

#[derive(Default)]
pub(super) struct Swipe {
    drag: Option<Pixels>,
    motion: TokenTransitionState<f32>,
    pub(super) dismissing: bool,
}

impl Swipe {
    pub(super) fn offset(&self, height: Pixels, window: &mut Window, cx: &mut App) -> Pixels {
        self.drag.unwrap_or_else(|| {
            let target = if self.dismissing {
                f32::from(height)
            } else {
                0.
            };
            px(self.motion.follow(target, MotionToken::FastSpatial, window, cx).clamp(0., f32::from(height)))
        })
    }

    /// Positive travel is towards the edge where this surface disappears.
    pub(super) fn pan(&mut self, phase: TouchPhase, travel: Pixels, height: Pixels, threshold: Pixels, window: &mut Window, cx: &mut App) {
        if phase == TouchPhase::Started {
            self.drag = Some(self.offset(height, window, cx));
        }
        // Momentum and the tail of a gesture on a previous banner have no start.
        let Some(distance) = self.drag else {
            return;
        };
        let distance = (distance + travel).max(px(0.)).min(height);
        match phase {
            TouchPhase::Started | TouchPhase::Moved => self.drag = Some(distance),
            TouchPhase::Ended | TouchPhase::Cancelled => {
                self.drag = None;
                self.dismissing = phase == TouchPhase::Ended && distance >= threshold;
                self.motion = TokenTransitionState::default();
                self.motion.follow(f32::from(distance), MotionToken::FastSpatial, window, cx);
            }
        }
    }
}

/// Keep the hit area still while the content follows the finger. Key the
/// gesture by the item so its successor starts at rest.
pub fn swipe_up_to_dismiss(
    id: impl Into<ElementId>,
    height: Pixels,
    content: impl IntoElement,
    on_dismiss: impl FnOnce(&(), &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let swipe = window.use_keyed_state((id.into(), "swipe-up"), cx, |_, _| Swipe::default());
    let (offset, dismissing) = swipe.update(cx, |s, cx| (s.offset(height, window, cx), s.dismissing));
    if dismissing && offset >= height {
        window.defer(cx, move |window, cx| on_dismiss(&(), window, cx));
    }
    let surface = div()
        .relative()
        .w_full()
        .h(height)
        .overflow_hidden()
        .occlude()
        .on_scroll(move |event, window, cx| {
            if event.source != ScrollSource::Touch {
                return;
            }
            cx.stop_propagation();
            if !dismissing && let ScrollDelta::Pixels(delta) = event.delta {
                swipe.update(cx, |s, cx| {
                    s.pan(event.touch_phase, -delta.y, height, DISMISS_DISTANCE, window, cx);
                    cx.notify();
                });
            }
        })
        .child(div().relative().top(-offset).size_full().child(content));
    if dismissing {
        surface.child(div().absolute().inset_0().occlude())
    } else {
        surface
    }
}
