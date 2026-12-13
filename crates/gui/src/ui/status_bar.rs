//! The pieces of the status bar: its flat buttons, and the popup a button can open
//! above itself (the branch picker today).

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::{Icon, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::popup;

/// Space between a button and the popup above it.
const POPUP_GAP: Pixels = px(4.);

/// Explicit newlines must not turn a fixed-height status bar into multiline text.
pub fn message_summary(message: &str) -> &str {
    message.split(['\r', '\n', '\u{0085}', '\u{2028}', '\u{2029}']).map(str::trim).find(|line| !line.is_empty()).unwrap_or_default()
}

/// One clipped line in the bar; clicking it can open the complete message above the bar.
pub fn message_button(message: &str, fg: Hsla, anchor: &PopupAnchor, open: bool) -> Stateful<Div> {
    h_flex()
        .id("status-message")
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_hidden()
        .cursor_pointer()
        .hover(|style| style.bg(fg.opacity(0.15)))
        .when(open, |element| element.bg(fg.opacity(0.2)))
        .child(div().flex_1().min_w_0().truncate().child(message_summary(message).to_string()))
        .child(anchor.tracker())
}

/// Where a button was last drawn, so that its popup opens right above it. Each
/// button that opens a popup keeps one for as long as it exists.
#[derive(Clone, Default)]
pub struct PopupAnchor(Rc<Cell<Option<Bounds<Pixels>>>>);

impl PopupAnchor {
    /// Whether `other` is the anchor of the same button.
    pub fn is(&self, other: &PopupAnchor) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    /// What a button holds, over all of itself, to record here where it is drawn.
    fn tracker(&self) -> impl IntoElement + use<> {
        let anchor = self.clone();
        canvas(move |bounds, _, _| anchor.0.set(Some(bounds)), |_, _, _, _| {}).absolute().size_full()
    }
}

/// A flat, full-height button showing an icon and a label in the bar's text color.
/// Add its tooltip and its click handler.
pub fn button(id: impl Into<ElementId>, icon: Icon, label: impl Into<SharedString>, fg: Hsla) -> Stateful<Div> {
    h_flex()
        .id(id)
        .flex_none()
        .h_full()
        .px_2()
        .gap_1()
        .cursor_pointer()
        .hover(|s| s.bg(fg.opacity(0.15)))
        .child(icon.xsmall().text_color(fg))
        .child(label.into())
}

/// A [`button`] that opens a popup: it stays lit while the popup is `open` and
/// records where it is in `anchor`. Show the popup with [`popup`].
pub fn popup_button(
    id: impl Into<ElementId>,
    icon: Icon,
    label: impl Into<SharedString>,
    fg: Hsla,
    anchor: &PopupAnchor,
    open: bool,
) -> Stateful<Div> {
    button(id, icon, label, fg)
        .relative()
        .when(open, |el| el.bg(fg.opacity(0.2)))
        .child(anchor.tracker())
}

/// The layer that shows `content` right above the button at `anchor`. Put it last in
/// the window's root; a click anywhere outside the content runs `on_dismiss`.
pub fn popup(
    anchor: &PopupAnchor,
    content: impl IntoElement,
    on_dismiss: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let above = anchored().anchor(Anchor::BottomLeft).offset(point(px(0.), -POPUP_GAP));
    let above = match anchor.0.get() {
        Some(button) => above.attach(button, Anchor::TopLeft),
        None => above,
    };
    popup::backdrop("status-popup-backdrop", on_dismiss).child(above.child(content))
}

/// Size of an [`icon_button`]'s icon: bigger than the bar's text, so it is easy to see and to hit.
const ICON_SIZE: Pixels = px(16.);

/// A flat, full-height button showing only an icon, in `color`. Add its tooltip and its click handler.
pub fn icon_button(id: impl Into<ElementId>, icon: Icon, color: Hsla) -> Stateful<Div> {
    h_flex()
        .id(id)
        .flex_none()
        .h_full()
        .px_2()
        .items_center()
        .cursor_pointer()
        .hover(|s| s.bg(color.opacity(0.15)))
        .child(icon.size(ICON_SIZE).text_color(color))
}

/// Height of a [`toggle_button`]: shorter than the bar, so its lit background reads as a key.
const TOGGLE_HEIGHT: Pixels = px(20.);

/// A button showing only an icon, in `color`, that turns something on and off: while
/// `on`, it is lit and its icon is at full strength; while off, its icon is dimmed.
/// Add its tooltip and its click handler.
pub fn toggle_button(id: impl Into<ElementId>, icon: Icon, on: bool, color: Hsla) -> Stateful<Div> {
    let (icon_color, hover) = if on {
        (color, color.opacity(0.3))
    } else {
        (color.opacity(0.55), color.opacity(0.15))
    };
    h_flex()
        .id(id)
        .flex_none()
        .h(TOGGLE_HEIGHT)
        .px_1p5()
        .items_center()
        .rounded(px(4.))
        .cursor_pointer()
        .when(on, |el| el.bg(color.opacity(0.22)))
        .hover(move |s| s.bg(hover))
        .child(icon.size(ICON_SIZE).text_color(icon_color))
}

#[cfg(test)]
mod tests {
    use super::message_summary;

    #[test]
    fn exception_details_stay_out_of_the_status_line() {
        let message = "Exception: Azure.RequestFailedException: Authentication failed\r\nRequestId: abc\r\nStatus: 403\r\n<Error>details</Error>";
        assert_eq!(message_summary(message), "Exception: Azure.RequestFailedException: Authentication failed");
    }

    #[test]
    fn handles_empty_lines_and_other_line_separators() {
        assert_eq!(message_summary("\r\n  \n Paused\nDetails"), "Paused");
        assert_eq!(message_summary("Running"), "Running");
        assert_eq!(message_summary("\r\n  "), "");
        for separator in ['\r', '\n', '\u{0085}', '\u{2028}', '\u{2029}'] {
            assert_eq!(message_summary(&format!("Error{separator}Details")), "Error");
        }
    }
}
