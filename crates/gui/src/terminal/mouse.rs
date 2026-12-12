//! Wheel input for applications that own the terminal's mouse or alternate screen.

use alacritty_terminal::term::TermMode;
use gpui_kit::Modifiers;

/// `None` leaves scrolling to the terminal's local history. Coordinates are zero-based cells.
pub(super) fn wheel_bytes(mode: TermMode, modifiers: Modifiers, column: usize, row: usize, lines: i32) -> Option<Vec<u8>> {
    if modifiers.shift || lines == 0 {
        return None;
    }
    let sequence = if mode.intersects(TermMode::MOUSE_MODE) {
        let wheel = if lines > 0 {
            64
        } else {
            65
        };
        let button = wheel + 8 * (modifiers.alt as u8) + 16 * (modifiers.control as u8);
        if mode.contains(TermMode::SGR_MOUSE) {
            format!("\x1b[<{button};{};{}M", column + 1, row + 1).into_bytes()
        } else {
            let limit = if mode.contains(TermMode::UTF8_MOUSE) {
                2014
            } else {
                222
            };
            if column > limit || row > limit {
                return Some(Vec::new());
            }
            let mut bytes = vec![0x1b, b'[', b'M', button + 32];
            for coordinate in [column, row] {
                let value = (coordinate + 33) as u32;
                if mode.contains(TermMode::UTF8_MOUSE) {
                    let mut buffer = [0; 4];
                    bytes.extend_from_slice(char::from_u32(value).unwrap().encode_utf8(&mut buffer).as_bytes());
                } else {
                    bytes.push(value as u8);
                }
            }
            bytes
        }
    } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
        let prefix = if mode.contains(TermMode::APP_CURSOR) {
            "\x1bO"
        } else {
            "\x1b["
        };
        let direction = if lines > 0 {
            'A'
        } else {
            'B'
        };
        format!("{prefix}{direction}").into_bytes()
    } else {
        return None;
    };
    Some(sequence.repeat(lines.unsigned_abs() as usize))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_wheel_direction_position_and_modifiers() {
        let mode = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        assert_eq!(wheel_bytes(mode, Modifiers::default(), 4, 2, 2).unwrap(), b"\x1b[<64;5;3M\x1b[<64;5;3M");
        let modifiers = Modifiers { control: true, alt: true, ..Modifiers::default() };
        assert_eq!(wheel_bytes(mode, modifiers, 4, 2, -1).unwrap(), b"\x1b[<89;5;3M");
    }

    #[test]
    fn supports_legacy_mouse_coordinates() {
        let mode = TermMode::MOUSE_DRAG;
        assert_eq!(wheel_bytes(mode, Modifiers::default(), 4, 2, -1).unwrap(), b"\x1b[Ma%#");
        assert!(wheel_bytes(mode, Modifiers::default(), 223, 2, 1).unwrap().is_empty());
        assert_eq!(wheel_bytes(mode | TermMode::UTF8_MOUSE, Modifiers::default(), 223, 2, 1).unwrap(), "\x1b[M`\u{100}#".as_bytes());
    }

    #[test]
    fn alternate_screen_scrolls_with_cursor_keys_unless_disabled() {
        let mode = TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL;
        assert_eq!(wheel_bytes(mode, Modifiers::default(), 0, 0, 1).unwrap(), b"\x1b[A");
        assert_eq!(wheel_bytes(mode | TermMode::APP_CURSOR, Modifiers::default(), 0, 0, -1).unwrap(), b"\x1bOB");
        assert!(wheel_bytes(TermMode::ALT_SCREEN, Modifiers::default(), 0, 0, 1).is_none());
    }

    #[test]
    fn shell_and_shift_wheel_use_local_history() {
        assert!(wheel_bytes(TermMode::default(), Modifiers::default(), 0, 0, 1).is_none());
        let modifiers = Modifiers { shift: true, ..Modifiers::default() };
        assert!(wheel_bytes(TermMode::MOUSE_MOTION | TermMode::SGR_MOUSE, modifiers, 0, 0, 1).is_none());
    }
}
