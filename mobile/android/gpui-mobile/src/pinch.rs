//! Offer a two-finger gesture to the view under its midpoint. Only a view
//! that claims it interrupts GPUI's normal single-contact recognizer.

use gpui::{point, PinchEvent, Pixels, Point, TouchEvent, TouchPhase};

#[derive(Default)]
pub(crate) struct Pinch {
    contacts: Vec<TouchEvent>,
    claimed: bool,
    span: Option<f32>,
}

impl Pinch {
    pub(crate) fn relay(
        &mut self,
        event: TouchEvent,
        mut offer: impl FnMut(PinchEvent) -> bool,
    ) -> Option<TouchEvent> {
        use TouchPhase::*;
        if event.phase == Started {
            self.contacts.push(event.clone());
            if self.contacts.len() == 2 && !self.claimed {
                let (position, span) = self.geometry();
                if offer(pinch(position, Started, 0.)) {
                    self.claimed = true;
                    self.span = Some(span);
                    let mut first = self.contacts[0].clone();
                    first.phase = Cancelled;
                    return Some(first);
                }
            }
        } else if let Some(ix) = self.contacts.iter().position(|p| p.id == event.id) {
            self.contacts[ix] = event.clone();
            if ix < 2 && self.span.is_some() {
                let (position, span) = self.geometry();
                if matches!(event.phase, Ended | Cancelled) {
                    self.span = None;
                    offer(pinch(position, event.phase, 0.));
                } else if let Some(previous) = self.span.replace(span) {
                    offer(pinch(position, Moved, span / previous - 1.));
                }
            }
            if matches!(event.phase, Ended | Cancelled) {
                self.contacts.remove(ix);
            }
        }
        // Lifting the first finger must not turn the remaining one into a tap.
        let consumed = self.claimed;
        if self.contacts.is_empty() {
            self.claimed = false;
        }
        (!consumed).then_some(event)
    }

    fn geometry(&self) -> (Point<Pixels>, f32) {
        let a = self.contacts[0].position;
        let b = self.contacts[1].position;
        let center = point((a.x + b.x) / 2., (a.y + b.y) / 2.);
        (center, ((a - b).magnitude() as f32).max(8.))
    }
}

fn pinch(position: Point<Pixels>, phase: TouchPhase, delta: f32) -> PinchEvent {
    PinchEvent {
        position,
        phase,
        delta,
        modifiers: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{px, TouchId, TouchPhase::*};

    fn contact(id: u64, phase: TouchPhase, x: f32) -> TouchEvent {
        TouchEvent {
            id: TouchId(id),
            phase,
            position: point(px(x), px(50.)),
            ..Default::default()
        }
    }

    #[test]
    fn claimed_pinch_cancels_the_tap_and_zooms_around_the_midpoint() {
        let mut pinch = Pinch::default();
        let mut events = Vec::new();
        let mut relay = |event| {
            pinch.relay(event, |e| {
                events.push(e);
                true
            })
        };
        assert_eq!(relay(contact(1, Started, 10.)).unwrap().phase, Started);
        let cancel = relay(contact(2, Started, 50.)).unwrap();
        assert_eq!((cancel.id, cancel.phase), (TouchId(1), Cancelled));
        assert!(relay(contact(2, Moved, 90.)).is_none());
        assert!(relay(contact(1, Moved, 50.)).is_none());
        assert!(relay(contact(2, Ended, 90.)).is_none());
        assert!(relay(contact(1, Ended, 50.)).is_none());
        assert!(relay(contact(3, Started, 5.)).is_some());
        assert_eq!(events.len(), 4);
        assert_eq!(events[0].phase, Started);
        assert_eq!(events[1].position, point(px(50.), px(50.)));
        assert_eq!(events[1].delta, 1.);
        assert_eq!(events[2].delta, -0.5);
        assert_eq!(events[3].phase, Ended);
    }

    #[test]
    fn unclaimed_contacts_pass_through_and_cancellation_resets_the_pair() {
        let mut pinch = Pinch::default();
        for phase in [Started, Moved, Cancelled] {
            for id in [1, 2] {
                assert_eq!(
                    pinch
                        .relay(contact(id, phase, 10.), |_| false)
                        .unwrap()
                        .phase,
                    phase
                );
            }
        }
        for id in [3, 4, 5] {
            pinch.relay(contact(id, Started, 10.), |_| true);
        }
        let mut phases = Vec::new();
        for id in [5, 3, 4] {
            assert!(pinch
                .relay(contact(id, Cancelled, 10.), |e| {
                    phases.push(e.phase);
                    true
                })
                .is_none());
        }
        assert_eq!(phases, [Cancelled]);
        assert!(pinch.relay(contact(6, Started, 20.), |_| true).is_some());
    }
}
