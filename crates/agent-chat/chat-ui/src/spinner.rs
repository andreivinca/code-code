// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf: crates/loft-ui/src/spinner.rs, and changed: it has the ring of a thread that waits.
//! Everything that moves in a loop, by one clock: the spinner, and what
//! fades (the "Thinking…" pulse, a waiting thread, a working subagent's halo).
//!
//! A frame is the whole window, laid out and painted again, and something
//! loops on screen for as long as an agent is at work. Left to itself each
//! looping thing asks for a frame at every refresh of the display: 120
//! windows a second, 42% of a CPU core (measured) for as long as any thread
//! ran. Here the clock decides when the window is drawn for them: twenty
//! times a second while something fades, ten while only spinners turn, five
//! while only the rings of waiting threads do, which can go on for hours, and
//! not at all once nothing that loops is on screen (or the window is).
//!
//! So the spinner turns in steps, as the system's does: eight spokes, the
//! brightest leading and the rest fading behind it, one spoke on every
//! tenth of a second. Eight even spokes turning smoothly need sixty frames a
//! second to be seen to turn at all.

use gpui_kit::component::{Icon, Sizable, Size};
use gpui_kit::{
    AnyElement, App, EntityId, Global, Hsla, IntoElement, ParentElement as _, RenderOnce,
    Styled as _, Transformation, Window, div, percentage, px, prelude::FluentBuilder as _,
};
use std::time::Duration;
use web_time::Instant;

/// The spinner's drawing (see `assets.rs`).
pub(crate) const SPOKES: &str = "spinner/spokes.svg";
/// The drawing of a waiting thread's ring.
pub(crate) const DOTTED_RING: &str = "spinner/dotted-ring.svg";

/// The clock's tick.
const TICK: Duration = Duration::from_millis(50);

/// The ticks from one drawing to the next of what fades, of a spinner and of a
/// waiting thread's ring.
const FADES: u64 = 1;
const SPINS: u64 = 2;
const DRIFTS: u64 = 4;

/// Spokes, and so steps to a turn: once round in 0.8 s.
const STEPS: u64 = 8;

/// Steps to a turn of a waiting thread's ring, each a pixel along it: once round in 4.8 s.
const RING_STEPS: u64 = 24;

#[derive(Default)]
struct Clock {
    /// Ticks so far (it stops while nothing that loops is being drawn).
    ticks: u64,
    /// When the first looping thing was drawn: what fades goes by this.
    began: Option<Instant>,
    /// The views drawn since they were last told to draw, with something
    /// looping in them.
    views: Vec<EntityId>,
    /// How many ticks pass until they are told, as the fastest thing in them
    /// needs; `None` while there are none.
    every: Option<u64>,
    /// The task that ticks is alive.
    running: bool,
}

impl Global for Clock {}

/// Have the view now being drawn drawn again within `every` ticks of the clock,
/// starting it if it stopped.
fn keep_drawing(every: u64, window: &Window, cx: &mut App) {
    if cx.reduce_motion() {
        return;
    }
    let view = window.current_view();
    let clock = cx.default_global::<Clock>();
    if !clock.views.contains(&view) {
        clock.views.push(view);
    }
    clock.every = Some(clock.every.map_or(every, |fastest| fastest.min(every)));
    clock.began.get_or_insert_with(Instant::now);
    if std::mem::replace(&mut clock.running, true) {
        return;
    }
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(TICK).await;
            let more = cx.update(|cx| {
                let clock = cx.global_mut::<Clock>();
                clock.ticks += 1;
                // What is drawn looks the same until then.
                if clock.every.is_some_and(|every| !clock.ticks.is_multiple_of(every)) {
                    return true;
                }
                clock.every = None;
                let views = std::mem::take(&mut clock.views);
                if views.is_empty() {
                    // Nothing that loops was drawn since the last time: it
                    // is off screen, or the window is. The next one drawn
                    // starts the clock again.
                    clock.running = false;
                    return false;
                }
                for view in views {
                    cx.notify(view);
                }
                true
            });
            if !more {
                break;
            }
        }
    })
    .detach();
}

/// How far round the spinner is, in steps. All spinners turn together.
fn step(window: &Window, cx: &mut App) -> u64 {
    keep_drawing(SPINS, window, cx);
    cx.default_global::<Clock>().ticks / SPINS % STEPS
}

/// Where this moment is in a loop `period` long, from 0 to 1.
fn phase(period: Duration, window: &Window, cx: &mut App) -> f32 {
    keep_drawing(FADES, window, cx);
    match cx.default_global::<Clock>().began {
        Some(began) if !period.is_zero() => {
            (began.elapsed().as_nanos() % period.as_nanos()) as f32 / period.as_nanos() as f32
        }
        // Nothing moves (the system's "reduce motion" is on).
        _ => 0.,
    }
}

/// Something that goes round a loop `period` long: `draw` makes it for a
/// point in the loop (0 to 1), and the clock has it drawn again as the loop
/// goes on.
pub(crate) fn looping(period: Duration, draw: impl FnOnce(f32) -> AnyElement + 'static) -> Looping {
    Looping {
        period,
        draw: Box::new(draw),
    }
}

#[derive(IntoElement)]
pub(crate) struct Looping {
    period: Duration,
    draw: Box<dyn FnOnce(f32) -> AnyElement>,
}

impl RenderOnce for Looping {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        (self.draw)(phase(self.period, window, cx))
    }
}

/// A turning loader.
#[derive(Default, IntoElement)]
pub struct Spinner {
    size: Size,
    color: Option<Hsla>,
}

impl Spinner {
    pub fn new() -> Self {
        Self {
            size: Size::Medium,
            color: None,
        }
    }

    pub fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }
}

impl Sizable for Spinner {
    fn with_size(mut self, size: impl Into<Size>) -> Self {
        self.size = size.into();
        self
    }
}

impl RenderOnce for Spinner {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let turned = step(window, cx) as f32 / STEPS as f32;
        div().child(
            Icon::empty()
                .path(SPOKES)
                .with_size(self.size)
                .when_some(self.color, |icon, color| icon.text_color(color))
                .transform(Transformation::rotate(percentage(turned))),
        )
    }
}

/// The ring of a thread whose agent rests until what it waits for ends: dots on a
/// circle `size` pixels wide, which turn slowly.
#[derive(IntoElement)]
pub(crate) struct WaitingRing {
    size: f32,
    color: Hsla,
}

impl WaitingRing {
    pub(crate) fn new(size: f32, color: Hsla) -> Self {
        Self { size, color }
    }
}

impl RenderOnce for WaitingRing {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        keep_drawing(DRIFTS, window, cx);
        let step = cx.default_global::<Clock>().ticks / DRIFTS % RING_STEPS;
        Icon::empty()
            .path(DOTTED_RING)
            .with_size(px(self.size))
            .text_color(self.color)
            .transform(Transformation::rotate(percentage(step as f32 / RING_STEPS as f32)))
    }
}
