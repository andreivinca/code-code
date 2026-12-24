//! The terminal code-code draws in: made ready for a full-screen program with a mouse,
//! and given back as it was, also when the program panics.

use std::io::{self, Write as _, stdout};
use std::panic;
use std::sync::Once;

use code_code_tui_kit::console;
use code_code_tui_kit::theme::Colors;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags};
use ratatui::crossterm::terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode, supports_keyboard_enhancement};
use ratatui::crossterm::{cursor, execute};

/// The terminal while code-code has it; dropping it gives it back.
pub struct Screen {
    pub terminal: Terminal<CrosstermBackend<io::Stdout>>,
    colors: Colors,
}

impl Screen {
    /// The terminal, which draws `colors`.
    pub fn open(colors: Colors) -> io::Result<Self> {
        enable_raw_mode()?;
        restore_on_panic(colors);
        if colors == Colors::Console {
            write!(stdout(), "{}", console::set_palette())?;
        }
        execute!(stdout(), EnterAlternateScreen, EnableMouseCapture)?;
        // A Windows console would pass the marks around a paste on as keys (`input`).
        if !cfg!(windows) {
            execute!(stdout(), EnableBracketedPaste)?;
        }
        // Terminals that tell Ctrl+Shift+P from Ctrl+P do so only once asked.
        if supports_keyboard_enhancement().unwrap_or(false) {
            execute!(stdout(), PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES))?;
        }
        Ok(Self { terminal: Terminal::new(CrosstermBackend::new(stdout()))?, colors })
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        restore(self.colors);
    }
}

/// Give the terminal, which draws `colors`, back. Each step is tried whatever became of the others.
fn restore(colors: Colors) {
    let _ = execute!(stdout(), PopKeyboardEnhancementFlags);
    let _ = execute!(stdout(), DisableBracketedPaste, DisableMouseCapture, LeaveAlternateScreen, cursor::Show);
    if colors == Colors::Console {
        let _ = write!(stdout(), "{}", console::RESET_PALETTE);
        let _ = stdout().flush();
    }
    let _ = disable_raw_mode();
}

/// Have a panic give the terminal back before it is reported, so its message can be read.
fn restore_on_panic(colors: Colors) {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let report = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            restore(colors);
            report(info);
        }));
    });
}

/// Put `text` on the clipboard of the computer the terminal runs on, which may not be this
/// one: the terminal does it, when asked with the sequence OSC 52.
pub fn copy(text: &str) -> io::Result<()> {
    let mut out = stdout();
    write!(out, "\x1b]52;c;{}\x07", base64(text.as_bytes()))?;
    out.flush()
}

/// `bytes` in base64, as OSC 52 takes them.
fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let bits = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8) | u32::from(*chunk.get(2).unwrap_or(&0));
        for ix in 0..4 {
            match ix <= chunk.len() {
                true => out.push(char::from(DIGITS[(bits >> (18 - 6 * ix)) as usize & 63])),
                false => out.push('='),
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::base64;

    #[test]
    fn copied_text_is_padded_base64() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64("foobar".as_bytes()), "Zm9vYmFy");
    }
}
