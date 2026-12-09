//! Keystrokes as the bytes a terminal program expects.

use gpui_kit::Keystroke;

pub(super) fn key_to_bytes(keystroke: &Keystroke, app_cursor: bool) -> Option<Vec<u8>> {
    let m = &keystroke.modifiers;
    let key = keystroke.key.as_str();
    let csi = |code: &str| -> Vec<u8> {
        let ss3 = app_cursor && !m.shift && !m.control && !m.alt;
        let modifier = 1 + (m.shift as u8) + 2 * (m.alt as u8) + 4 * (m.control as u8);
        if modifier > 1 {
            format!("\x1b[1;{modifier}{code}").into_bytes()
        } else if ss3 {
            format!("\x1bO{code}").into_bytes()
        } else {
            format!("\x1b[{code}").into_bytes()
        }
    };
    let tilde = |n: u8| format!("\x1b[{n}~").into_bytes();
    let bytes = match key {
        "enter" if m.shift || m.control => {
            let modifier = 1 + (m.shift as u8) + 2 * (m.alt as u8) + 4 * (m.control as u8);
            format!("\x1b[13;{modifier}u").into_bytes()
        }
        "enter" if m.alt => b"\x1b\r".to_vec(),
        "enter" => b"\r".to_vec(),
        "backspace" if m.control => b"\x08".to_vec(),
        "backspace" => b"\x7f".to_vec(),
        "tab" if m.shift => b"\x1b[Z".to_vec(),
        "tab" => b"\t".to_vec(),
        "escape" => b"\x1b".to_vec(),
        "up" => csi("A"),
        "down" => csi("B"),
        "right" => csi("C"),
        "left" => csi("D"),
        "home" => csi("H"),
        "end" => csi("F"),
        "insert" => tilde(2),
        "delete" => tilde(3),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "f1" => b"\x1bOP".to_vec(),
        "f2" => b"\x1bOQ".to_vec(),
        "f3" => b"\x1bOR".to_vec(),
        "f4" => b"\x1bOS".to_vec(),
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        "space" if m.control => vec![0],
        _ if m.control && !m.alt && key.len() == 1 => {
            let c = key.as_bytes()[0].to_ascii_lowercase();
            match c {
                b'a'..=b'z' => vec![c - b'a' + 1],
                b'[' => vec![0x1b],
                b'\\' => vec![0x1c],
                b']' => vec![0x1d],
                _ => return None,
            }
        }
        _ => {
            let text = keystroke.key_char.clone().or_else(|| (key == "space").then(|| " ".to_string()))?;
            let mut out = Vec::new();
            if m.alt && !m.control {
                out.push(0x1b);
            }
            out.extend_from_slice(text.as_bytes());
            out
        }
    };
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_preserves_modifiers() {
        for (key, expected) in [
            ("enter", &b"\r"[..]),
            ("shift-enter", &b"\x1b[13;2u"[..]),
            ("ctrl-enter", &b"\x1b[13;5u"[..]),
            ("ctrl-shift-enter", &b"\x1b[13;6u"[..]),
            ("alt-enter", &b"\x1b\r"[..]),
            ("alt-shift-enter", &b"\x1b[13;4u"[..]),
            ("ctrl-j", &b"\n"[..]),
        ] {
            assert_eq!(key_to_bytes(&Keystroke::parse(key).unwrap(), false).unwrap(), expected, "{key}");
        }
    }
}
