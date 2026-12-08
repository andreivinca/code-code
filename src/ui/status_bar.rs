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

/// Where a button was last drawn, so that its popup opens right above it. Each
/// button that opens a popup keeps one for as long as it exists.
#[derive(Clone, Default)]
pub struct PopupAnchor(Rc<Cell<Option<Bounds<Pixels>>>>);

impl PopupAnchor {
    /// Whether `other` is the anchor of the same button.
    pub fn is(&self, other: &PopupAnchor) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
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
    let anchor = anchor.clone();
    button(id, icon, label, fg)
        .relative()
        .when(open, |el| el.bg(fg.opacity(0.2)))
        .child(canvas(move |bounds, _, _| anchor.0.set(Some(bounds)), |_, _, _, _| {}).absolute().size_full())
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
