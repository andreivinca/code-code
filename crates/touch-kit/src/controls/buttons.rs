//! Adjacent buttons with a common outline.

use std::rc::Rc;

use gpui_kit::component::h_flex;
use gpui_kit::{AnyElement, App, Div, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Role, StatefulInteractiveElement as _, Styled, Window, px};
use gpui_kit_material::components::{ButtonSize, IconButton, IconButtonVariant, MaterialButton};
use gpui_kit_material::icons::Icon;

/// The side of a compact phone button.
pub const TOUCH_TARGET: Pixels = px(44.);

/// How far apart the buttons of a group stand, and how round the corners
/// between them are: the group's outer ends are round.
/// Both as a share of the buttons' height: 3 and 10 of a finger's 44, so a
/// shorter group keeps the same shape.
const GROUPED_BUTTON_GAP: f32 = 3. / 44.;
const GROUPED_BUTTON_INNER_RADIUS: f32 = 10. / 44.;

/// How much of a button its round end takes from what stands in it, as a share of its
/// height: centred on the whole button, that would seem too close to the round end.
const GROUPED_BUTTON_ROUND_INSET: f32 = 4. / 44.;

/// The room beside what a button with a mark holds, and between its icon and the mark.
const MARKED_PADDING: Pixels = px(12.);
const MARK_GAP: Pixels = px(8.);

/// `buttons` standing together in a row, as a phone's top bar groups them
/// (Claude's app has its search and its menu so): each its own surface, a
/// gap apart, shaped by its caller with [`grouped_button`] for the same `height`.
pub fn button_group(buttons: impl IntoIterator<Item = AnyElement>, height: Pixels) -> Div {
    h_flex().flex_none().items_center().gap(height * GROUPED_BUTTON_GAP).children(buttons)
}

/// `button`, the `ix`th of a [`button_group`] of `count`, made `height` tall
/// and shaped for where it stands: round at the group's outer ends, its
/// corners only softened beside another button. What it holds has `padding` at its sides
/// and stands in the middle as the eye sees it, away from a round end.
pub fn grouped_button<E: Styled>(button: E, ix: usize, count: usize, height: Pixels, padding: Pixels) -> E {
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
    let (before, after) = match start == end {
        true => (padding, padding),
        false if start == outer => (padding + height * GROUPED_BUTTON_ROUND_INSET, padding),
        false => (padding, padding + height * GROUPED_BUTTON_ROUND_INSET),
    };
    button.h(height).pl(before).pr(after).rounded_tl(start).rounded_bl(start).rounded_tr(end).rounded_br(end)
}

/// One required choice among icon buttons. Material supplies the selection
/// colors and ripple. Only position in the group determines the corners.
pub fn icon_segments<T: Copy + Eq + 'static, I: Into<Icon>, const N: usize>(
    id: &'static str,
    label: &'static str,
    selected: T,
    options: [(T, &'static str, I, &'static str); N],
    on_change: impl Fn(&T, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    marked_icon_segments(id, label, selected, options, |_| None, on_change)
}

/// [`icon_segments`], each with what `mark` has for it beside its icon: a button with a mark is
/// as much wider as that takes.
pub fn marked_icon_segments<T: Copy + Eq + 'static, I: Into<Icon>, const N: usize>(
    id: &'static str,
    label: &'static str,
    selected: T,
    options: [(T, &'static str, I, &'static str); N],
    mark: impl Fn(T) -> Option<AnyElement>,
    on_change: impl Fn(&T, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let on_change = Rc::new(on_change);
    let segments = options.into_iter().enumerate().map(|(index, (value, id, icon, label))| {
        let on_change = on_change.clone();
        let button = IconButton::new(id, icon, label)
            .variant(IconButtonVariant::Tonal)
            .toggle(true)
            .selected(value == selected)
            .button_size(ButtonSize::ExtraSmall)
            .flex_none()
            .min_h(TOUCH_TARGET)
            .on_click(move |_, window, cx| {
                if value != selected {
                    on_change(&value, window, cx);
                }
            });
        match mark(value) {
            Some(mark) => {
                let button = MaterialButton::from(button).w_auto().gap(MARK_GAP).child(mark);
                grouped_button(button, index, N, TOUCH_TARGET, MARKED_PADDING).into_any_element()
            }
            None => grouped_button(button.w(TOUCH_TARGET), index, N, TOUCH_TARGET, Pixels::ZERO).into_any_element(),
        }
    });
    button_group(segments, TOUCH_TARGET).id(id).role(Role::Group).aria_label(label)
}
