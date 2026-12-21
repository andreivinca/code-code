// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf: crates/loft-ui/src/keymap.rs, and changed: the chat's embedded shortcuts and their labels only.
//! Scoped conversation bindings shared by the desktop and phone.

use crate::workspace::{
    ApproveOnce, ApproveSession, DenyRequest, FindInThread, Interrupt, SteerMessage,
};
use gpui_kit::{Action, App, KeyBinding, KeyBindingContextPredicate};

pub(crate) const STEER: &str = "secondary-enter";
pub(crate) const STOP: &str = "secondary-.";

/// Install only the chat's actions. The embedding app owns global bindings.
pub fn apply_embedded(cx: &mut App) {
    fn binding(keys: &str, action: impl Action, context: &str, cx: &App) -> KeyBinding {
        let predicate = KeyBindingContextPredicate::parse(context).expect("valid chat key context");
        KeyBinding::load(&normalize(keys), Box::new(action), Some(predicate.into()), false, None, cx)
            .expect("valid chat key binding")
    }

    let chat = "AgentChat";
    cx.bind_keys([
        binding("secondary-f", FindInThread, chat, cx),
        binding(STEER, SteerMessage, "Composer > Input", cx),
        binding(STOP, Interrupt, chat, cx),
        binding("secondary-enter", ApproveOnce, chat, cx),
        binding("secondary-shift-enter", ApproveSession, chat, cx),
        binding("secondary-shift-backspace", DenyRequest, chat, cx),
    ]);
    if crate::host::is_mac() {
        cx.bind_keys([binding("ctrl-f", FindInThread, chat, cx)]);
    }
}

/// `keys` as the hint text next to what they do, or "" on a phone, which has
/// no keyboard to press them on.
pub(crate) fn shown(keys: &str, cx: &App) -> String {
    if crate::layout::Layout::of(cx).is_phone() {
        String::new()
    } else {
        display(keys)
    }
}

/// A button's `label`, followed by the `keys` that do the same, except on a
/// phone.
pub(crate) fn with_keys(label: &str, keys: &str, cx: &App) -> String {
    match shown(keys, cx) {
        shown if shown.is_empty() => label.to_owned(),
        shown => format!("{label}  {shown}"),
    }
}

/// `secondary` spelled out for this OS.
fn normalize(keys: &str) -> String {
    let secondary = if crate::host::is_mac() { "cmd" } else { "ctrl" };
    keys.split_whitespace()
        .map(|stroke| {
            stroke
                .split('-')
                .map(|part| if part == "secondary" { secondary } else { part })
                .collect::<Vec<_>>()
                .join("-")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `cmd-shift-n` → `⇧⌘N` on macOS, `Ctrl+Shift+N` elsewhere.
pub(crate) fn display(keys: &str) -> String {
    let mac = crate::host::is_mac();
    normalize(keys)
        .split_whitespace()
        .map(|stroke| {
            // The key is last; `-` itself can be the key (`cmd--`).
            let (mods, key) = match stroke.strip_suffix("--") {
                Some(rest) => (rest, "-"),
                None => match stroke.rsplit_once('-') {
                    Some((mods, key)) => (mods, key),
                    None => ("", stroke),
                },
            };
            let mods: Vec<&str> = mods.split('-').filter(|m| !m.is_empty()).collect();
            let has = |m: &str| mods.contains(&m);
            let key = key_name(key, mac);
            if mac {
                let mut s = String::new();
                for (m, sym) in [
                    ("ctrl", "⌃"),
                    ("alt", "⌥"),
                    ("shift", "⇧"),
                    ("cmd", "⌘"),
                    ("fn", "fn "),
                ] {
                    if has(m) {
                        s.push_str(sym);
                    }
                }
                s + &key
            } else {
                let mut parts: Vec<String> = Vec::new();
                for (m, name) in [
                    ("ctrl", "Ctrl"),
                    ("alt", "Alt"),
                    ("shift", "Shift"),
                    ("cmd", "Win"),
                    ("win", "Win"),
                    ("super", "Super"),
                ] {
                    if has(m) {
                        parts.push(name.into());
                    }
                }
                parts.push(key);
                parts.join("+")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn key_name(key: &str, mac: bool) -> String {
    let named = match key {
        "enter" => Some(if mac { "↩" } else { "Enter" }),
        "backspace" => Some(if mac { "⌫" } else { "Backspace" }),
        "delete" => Some(if mac { "⌦" } else { "Delete" }),
        "escape" => Some("Esc"),
        "tab" => Some(if mac { "⇥" } else { "Tab" }),
        "space" => Some("Space"),
        "up" => Some("↑"),
        "down" => Some("↓"),
        "left" => Some("←"),
        "right" => Some("→"),
        "pageup" => Some("PgUp"),
        "pagedown" => Some("PgDn"),
        "home" => Some("Home"),
        "end" => Some("End"),
        _ => None,
    };
    match named {
        Some(n) => n.to_owned(),
        None => key.to_uppercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_keys_the_platform_way() {
        if cfg!(target_os = "macos") {
            assert_eq!(display("secondary-shift-n"), "⇧⌘N");
            assert_eq!(display("cmd-enter"), "⌘↩");
            assert_eq!(display("ctrl-`"), "⌃`");
            assert_eq!(display("cmd--"), "⌘-");
            assert_eq!(display("cmd-k cmd-s"), "⌘K ⌘S");
        } else {
            assert_eq!(display("secondary-shift-n"), "Ctrl+Shift+N");
            assert_eq!(display("secondary-enter"), "Ctrl+Enter");
        }
    }
}
