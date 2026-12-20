//! Touch scrolling across full-page navigation.

use std::cell::Cell;

use gpui_kit::{
    App, DispatchPhase, ElementId, IntoElement, ScrollEvent, ScrollSource, Styled as _,
    TouchPhase, Window, canvas,
};

/// Mount once before the content of a full-screen navigator. Pass the visible
/// destination's stable ID, including for navigation within a single view.
/// GPUI keeps sending Moved/Ended events at the release point after a fling.
/// Keying the state by destination drops it when the page leaves the screen,
/// so only a new gesture can scroll the next page, even when going Back.
pub fn page_scroll_guard<P: Into<ElementId>>(page: P, window: &mut Window, cx: &mut App) -> impl IntoElement + use<P> {
    let started = window.use_keyed_state((page.into(), "page-scroll"), cx, |_, _| Cell::new(false));
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            window.on_mouse_event(move |event: &ScrollEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture || event.source != ScrollSource::Touch {
                    return;
                }
                if event.touch_phase == TouchPhase::Started {
                    started.read(cx).set(true);
                } else if !started.read(cx).get() {
                    cx.stop_propagation();
                }
            });
        },
    )
    .absolute()
    .inset_0()
}
