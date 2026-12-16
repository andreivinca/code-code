//! The soft keyboard's side of the text fields. GPUI's text input doesn't say
//! what a field is for, so each field of the phone says it ([`follow`]), and
//! the platform's keyboard follows the focused one: a password's keys, the
//! Search key of a search, Enter breaking the line of the chat's composer.
//! A field that says nothing takes lines of text, as the composer does.

use std::rc::Rc;

use gpui_kit::component::input::InputState;
use gpui_kit::{App, Entity, Focusable as _, Global, Subscription, WeakFocusHandle, Window};

/// What a text field is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    /// Lines of text: Enter breaks the line.
    Lines,
    /// A line of text: the keyboard's Done hides it.
    Line,
    /// A line that seeks: the keyboard's Search presses Enter in the field.
    Search,
    /// A secret: the keyboard suggests and learns nothing, and its Go presses
    /// Enter in the field.
    Password,
}

/// How the platform's keyboard hears what the focused field is for.
pub type TellField = Rc<dyn Fn(Field)>;

/// The fields that said what they are for, and what the platform heard last.
#[derive(Default)]
struct Keyboard {
    tell: Option<TellField>,
    fields: Vec<(WeakFocusHandle, Field)>,
    told: Option<Field>,
}

impl Global for Keyboard {}

/// A field the keyboard follows, as long as this is kept.
pub struct Followed {
    _focus: [Subscription; 2],
}

/// Tell the platform's keyboard, through `tell`, what the focused field is
/// for, from now on. Call once at startup.
pub fn init(tell: TellField, cx: &mut App) {
    cx.default_global::<Keyboard>().tell = Some(tell);
}

/// `input` is for `field`: the keyboard follows it while it holds the focus,
/// as long as what is returned is kept.
pub fn follow(input: &Entity<InputState>, field: Field, window: &mut Window, cx: &mut App) -> Followed {
    let handle = input.read(cx).focus_handle(cx);
    let keyboard = cx.default_global::<Keyboard>();
    keyboard.fields.retain(|(followed, _)| followed.upgrade().is_some());
    keyboard.fields.push((handle.downgrade(), field));
    let gained = window.on_focus_in(&handle, cx, tell_focused);
    let lost = window.on_focus_out(&handle, cx, |_, window, cx| tell_focused(window, cx));
    Followed { _focus: [gained, lost] }
}

/// Tell the platform what the field holding the focus now is for, unless it
/// heard it last. Whichever field's focus listener runs first, the focus has
/// moved by then: what it says is the same.
fn tell_focused(window: &mut Window, cx: &mut App) {
    let focused = window.focused(cx);
    let keyboard = cx.default_global::<Keyboard>();
    let field = focused
        .and_then(|focused| keyboard.fields.iter().find(|(followed, _)| *followed == focused))
        .map_or(Field::Lines, |(_, field)| *field);
    if keyboard.told == Some(field) {
        return;
    }
    keyboard.told = Some(field);
    if let Some(tell) = &keyboard.tell {
        tell(field);
    }
}
