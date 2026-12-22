//! How the drawer slides: with the finger that drags it from the edge, then on to open
//! or closed.

use std::time::{Duration, Instant};

use gpui_kit::component::WindowExt as _;
use gpui_kit::{App, Context, DispatchPhase, IntoElement, Pixels, ScrollDelta, ScrollEvent, ScrollSource, Styled as _, TouchPhase, Window, canvas, px};
use gpui_kit_material::motion::{MotionToken, TokenTransitionState};
use gpui_kit_material::tokens::typography::rem;

use crate::phone::Phone;

/// Include the strip just inside Android's system Back gesture.
const EDGE: Pixels = px(36.);
/// A quick flick commits in its direction even before the halfway point.
const FLING_PX_PER_SECOND: f32 = 400.;
const STOPPED: Duration = Duration::from_millis(110);

/// How wide the drawer is, open.
pub(super) fn panel_width(window: &Window) -> Pixels {
    let insets = window.insets().effective();
    let available = window.viewport_size().width - insets.left - insets.right;
    rem(360.).to_pixels(window.rem_size()).min(available - px(56.)).max(px(0.))
}

struct Pan {
    last_move: Instant,
    velocity: Option<f32>,
    scrim_tap: bool,
}

/// How far out the drawer is.
#[derive(Default)]
pub(super) struct Slide {
    open: bool,
    /// The finger dragging it.
    pan: Option<Pan>,
    /// From 0, closed, to 1, open.
    reveal: f32,
    /// Takes it to open or closed once no finger drags it.
    motion: Option<TokenTransitionState<f32>>,
}

impl Slide {
    /// Whether it is open, or on its way there.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Slide open or closed from where it is, whatever a finger does.
    pub fn set_open(&mut self, open: bool) {
        self.open = open;
        self.pan = None;
    }

    /// Whether the user has it out: open, or dragged from the edge.
    pub fn active(&self) -> bool {
        self.open || (self.pan.is_some() && self.reveal > 0.)
    }

    /// Whether any of it shows, while it slides away too.
    pub fn visible(&self) -> bool {
        self.active() || self.reveal > 0.
    }

    /// How far out to draw it, from 0 to 1.
    pub fn follow(&mut self, window: &mut Window, cx: &mut App) -> f32 {
        if self.pan.is_none() {
            // Start the spring exactly where the finger left the panel.
            let motion = self.motion.get_or_insert_with(|| {
                let motion = TokenTransitionState::default();
                motion.follow(self.reveal, MotionToken::FastSpatial, window, cx);
                motion
            });
            let target = if self.open {
                1.
            } else {
                0.
            };
            self.reveal = motion.follow(target, MotionToken::FastSpatial, window, cx).clamp(0., 1.);
        }
        self.reveal
    }

    /// GPUI locks a touch pan to its starting axis. Its first scroll delta
    /// includes the travel up to that point. Momentum has no new start.
    fn swipe(&mut self, event: &ScrollEvent, window: &Window, cx: &mut App) -> bool {
        let ScrollDelta::Pixels(delta) = event.delta else {
            return false;
        };
        let width = panel_width(window);
        // A touch stopping momentum can start with zero delta, before GPUI
        // knows whether it will become a vertical scroll.
        if delta.y != px(0.) || width <= px(0.) {
            self.pan = None;
            return false;
        }
        let now = cx.background_executor().now();
        if event.touch_phase == TouchPhase::Started {
            if (self.reveal == 0. && delta.x < px(0.)) || (self.reveal == 1. && delta.x > px(0.)) {
                return false;
            }
            self.motion = None;
            // GPUI reports a tap that stops momentum as a zero-distance
            // pan instead of a click. A stationary tap outside still closes.
            let scrim_tap = self.open && event.position.x > window.insets().effective().left + width;
            self.pan = Some(Pan { last_move: now, velocity: None, scrim_tap });
        }
        let Some(pan) = &mut self.pan else {
            return false;
        };
        cx.stop_propagation();
        pan.scrim_tap &= delta.x == px(0.);
        self.reveal = (self.reveal + delta.x / width).clamp(0., 1.);
        let elapsed = now.duration_since(pan.last_move);
        match event.touch_phase {
            TouchPhase::Moved if delta.x != px(0.) => {
                // Smooth closely spaced samples without carrying velocity
                // across a pause or a change of direction.
                let dt = elapsed.as_secs_f32().max(0.008);
                let speed = f32::from(delta.x) / dt;
                let previous = pan.velocity.filter(|v| v.signum() == speed.signum()).unwrap_or(speed);
                pan.velocity = Some(previous + (speed - previous) * (dt / 0.05).min(1.));
                pan.last_move = now;
            }
            TouchPhase::Ended => {
                let fling = pan.velocity.filter(|v| elapsed <= STOPPED && v.abs() >= FLING_PX_PER_SECOND);
                self.open = !pan.scrim_tap && fling.map_or(self.reveal >= 0.5, |v| v > 0.);
                self.pan = None;
            }
            TouchPhase::Cancelled => self.pan = None,
            _ => {}
        }
        true
    }
}

impl Phone {
    /// Listen in capture so a chat, file or terminal cannot swallow the edge
    /// swipe. GPUI still owns tap, long press and vertical scrolling.
    pub(in crate::phone) fn edge_swipe(&self, banner_height: Pixels, cx: &Context<Self>) -> impl IntoElement + use<> {
        let phone = cx.entity().downgrade();
        let slide = &self.drawer.slide;
        let reveal = slide.reveal;
        let tracking = slide.open || slide.pan.is_some();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture || event.source != ScrollSource::Touch {
                        return;
                    }
                    // Even a stationary touch that stops momentum belongs to
                    // the banner above the drawer, not to the drawer scrim.
                    if event.position.y < window.insets().effective().top + banner_height {
                        return;
                    }
                    // A second drag can catch a closing panel where it is.
                    if !tracking && event.position.x > window.insets().effective().left + EDGE.max(panel_width(window) * reveal) {
                        return;
                    }
                    if window.has_active_dialog(cx) || code_code_touch_kit::has_bottom_sheet(window, cx) {
                        return;
                    }
                    let _ = phone.update(cx, |phone, cx| {
                        let was_active = phone.drawer.slide.active();
                        if phone.drawer.slide.swipe(event, window, cx) {
                            if !was_active && phone.drawer.slide.active() {
                                phone.leaving = None;
                                phone.refresh_thread_switch(cx);
                            } else {
                                cx.notify();
                            }
                        }
                    });
                });
            },
        )
        .absolute()
        .inset_0()
    }
}
