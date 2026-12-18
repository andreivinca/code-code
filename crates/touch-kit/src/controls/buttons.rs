//! Adjacent buttons with a common outline.

use gpui_kit::component::h_flex;
use gpui_kit::{AnyElement, Div, ParentElement as _, Pixels, Styled};

/// How far apart the buttons of a group stand, and how round the corners
/// between them are: the group's outer ends are round.
/// Both as a share of the buttons' height: 3 and 10 of a finger's 44, so a
/// shorter group keeps the same shape.
const GROUPED_BUTTON_GAP: f32 = 3. / 44.;
const GROUPED_BUTTON_INNER_RADIUS: f32 = 10. / 44.;

/// `buttons` standing together in a row, as a phone's top bar groups them
/// (Claude's app has its search and its menu so): each its own surface, a
/// gap apart, shaped by its caller with [`grouped_button`] for the same `height`.
pub fn button_group(buttons: impl IntoIterator<Item = AnyElement>, height: Pixels) -> Div {
    h_flex().flex_none().items_center().gap(height * GROUPED_BUTTON_GAP).children(buttons)
}

/// `button`, the `ix`th of a [`button_group`] of `count`, made `height` tall
/// and shaped for where it stands: round at the group's outer ends, its
/// corners only softened beside another button.
pub fn grouped_button<E: Styled>(button: E, ix: usize, count: usize, height: Pixels) -> E {
    let outer = height / 2.;
    let inner = height * GROUPED_BUTTON_INNER_RADIUS;
    let start = match ix {
        0 => outer,
        _ => inner,
    };
    let end = match ix + 1 == count {
        true => outer,
        false => inner,
    };
    button.h(height).rounded_tl(start).rounded_bl(start).rounded_tr(end).rounded_br(end)
}
