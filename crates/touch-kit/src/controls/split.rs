//! Two panes, one over the other, the line between them dragged to resize them, with a
//! finger as with a mouse.

use gpui_kit::{
    App, AppContext as _, Bounds, Div, Entity, Hitbox, HitboxBehavior, Hsla, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, Pixels, Point, Styled as _, TestSupportExt as _, TouchDragEvent, TouchPhase, Window, canvas, div, px, relative,
};

/// The height of the line between the panes, as much as a finger needs.
const LINE_HEIGHT: Pixels = px(20.);

/// The least part of the height either pane keeps.
const LEAST_SHARE: f32 = 0.15;

/// How two panes share their height.
pub struct Split {
    /// The part of it the lower one takes.
    lower: f32,
    /// Where they were last drawn.
    bounds: Bounds<Pixels>,
    /// How far from the line's middle it is held, while it is dragged.
    held: Option<Pixels>,
}

impl Split {
    /// Both panes as high.
    pub fn new(cx: &mut App) -> Entity<Self> {
        cx.new(|_| Self { lower: 0.5, bounds: Bounds::default(), held: None })
    }

    /// Take hold of the line, `line` now, at `at`.
    fn hold(&mut self, line: Bounds<Pixels>, at: Point<Pixels>) {
        self.held = Some(at.y - line.center().y);
    }

    /// Move the line, if it is held, to where the pointer is.
    fn drag(&mut self, at: Point<Pixels>) {
        let Some(held) = self.held.filter(|_| self.bounds.size.height > Pixels::ZERO) else {
            return;
        };
        let line = at.y - held;
        self.lower = ((self.bounds.bottom() - line) / self.bounds.size.height).clamp(LEAST_SHARE, 1. - LEAST_SHARE);
    }
}

/// `upper` over `lower`, sharing their height as `split` says, a grip in `color` on the
/// line between them.
pub fn split(split: &Entity<Split>, upper: impl IntoElement, lower: impl IntoElement, color: Hsla, cx: &App) -> Div {
    let share = split.read(cx).lower;
    let measured = split.clone();
    let measure = canvas(move |bounds, _, cx| measured.update(cx, |split, _| split.bounds = bounds), |_, _, _, _| {}).absolute().inset_0();
    let grip = div().w(px(36.)).h(px(4.)).rounded_full().bg(color);
    let line = div().id("split-line").relative().flex_none().h(LINE_HEIGHT).flex().items_center().justify_center().cursor_row_resize().child(grip).child(line_drag(split)).test_support();
    div()
        .relative()
        .size_full()
        .flex()
        .flex_col()
        .child(measure)
        .child(div().flex_1().min_h_0().child(upper))
        .child(line)
        .child(div().flex_none().h(relative(share)).child(lower))
}

/// What moves the line it covers, by a finger or a mouse that took hold of it.
fn line_drag(split: &Entity<Split>) -> impl IntoElement {
    let split = split.clone();
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, _| {
            on_finger(&split, bounds, hitbox.clone(), window);
            on_mouse(&split, bounds, hitbox, window);
        },
    )
    .absolute()
    .inset_0()
}

fn on_finger(split: &Entity<Split>, line: Bounds<Pixels>, hitbox: Hitbox, window: &mut Window) {
    let split = split.clone();
    window.on_mouse_event(move |event: &TouchDragEvent, phase, window, cx| {
        if !phase.bubble() {
            return;
        }
        if event.phase == TouchPhase::Started {
            if window.default_prevented() || !hitbox.is_hovered(window) {
                return;
            }
            window.prevent_default();
            split.update(cx, |split, _| split.hold(line, event.start_position));
        }
        if split.read(cx).held.is_none() {
            return;
        }
        cx.stop_propagation();
        split.update(cx, |split, cx| {
            split.drag(event.position);
            if matches!(event.phase, TouchPhase::Ended | TouchPhase::Cancelled) {
                split.held = None;
            }
            cx.notify();
        });
        window.refresh();
    });
}

fn on_mouse(split: &Entity<Split>, line: Bounds<Pixels>, hitbox: Hitbox, window: &mut Window) {
    let (holding, moving, leaving) = (split.clone(), split.clone(), split.clone());
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if phase.bubble() && event.button == MouseButton::Left && hitbox.is_hovered(window) {
            holding.update(cx, |split, _| split.hold(line, event.position));
            cx.stop_propagation();
        }
    });
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase.bubble() && moving.read(cx).held.is_some() {
            moving.update(cx, |split, _| split.drag(event.position));
            window.refresh();
        }
    });
    window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
        leaving.update(cx, |split, _| split.held = None);
    });
}

#[cfg(test)]
mod tests {
    use gpui_kit::{point, size};

    use super::*;

    #[test]
    fn the_line_goes_where_it_is_dragged_within_the_panes() {
        let bounds = Bounds { origin: point(px(0.), px(100.)), size: size(px(360.), px(400.)) };
        let mut split = Split { lower: 0.5, bounds, held: None };
        split.drag(point(px(10.), px(200.)));
        assert_eq!(split.lower, 0.5, "it moved without being held");

        let line = Bounds { origin: point(px(0.), px(290.)), size: size(px(360.), LINE_HEIGHT) };
        split.hold(line, point(px(10.), px(305.)));
        split.drag(point(px(10.), px(205.)));
        assert_eq!(split.lower, 0.75);
        split.drag(point(px(10.), px(0.)));
        assert_eq!(split.lower, 1. - LEAST_SHARE);
    }
}
