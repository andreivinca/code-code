//! Errors shown as notifications in the window's bottom right corner, until the
//! user dismisses them.

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::notification::Notification;
use gpui_kit::*;

/// Marks the notifications of errors, so the same error shown twice replaces the first.
struct ErrorToast;

/// Show `message` under `title` until the user dismisses it.
pub fn show_error(title: &str, message: &str, window: &mut Window, cx: &mut App) {
    let note = Notification::error(message.to_string())
        .title(title.to_string())
        .placement(Anchor::BottomRight)
        .autohide(false)
        .id1::<ErrorToast>(format!("{title}\n{message}"));
    window.push_notification(note, cx);
}
