//! The colors of the terminal UI: the desktop's, so both look like the same program.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

use crate::console;

pub const BACKGROUND: Color = rgb(0x1e1e1e);
pub const FOREGROUND: Color = rgb(0xdcdcdc);
/// The panels, the title bar and the tab bars.
pub const SIDEBAR: Color = rgb(0x1f1f1f);
pub const TITLE_BAR: Color = rgb(0x323235);
/// The Lead's and the projects' chats.
pub const CHAT: Color = rgb(0x181818);
pub const BORDER: Color = rgb(0x3f3f46);
pub const HOVER: Color = rgb(0x2a2d2e);
pub const ACTIVE: Color = rgb(0x37373d);
pub const MUTED: Color = rgb(0x9d9d9d);
/// Text that only guides the eye: line numbers, tree lines.
pub const FAINT: Color = rgb(0x5a5a5a);
/// Menus, palettes and prompts.
pub const POPOVER: Color = rgb(0x252526);
pub const INPUT: Color = rgb(0x2d2d30);
/// Where a message is written, while it has the keyboard.
pub const COMPOSER: Color = rgb(0x3a3749);
/// Selected text, and the row of a list selected with the keyboard.
pub const SELECTION: Color = rgb(0x264f78);
pub const BRIGHT: Color = rgb(0xffffff);
/// The accent: the app's name, what has the keyboard, projects.
pub const ACCENT: Color = rgb(0x8f7fe5);
/// The status bar while nothing runs.
pub const STATUS: Color = rgb(0x5b4fa8);
/// The status bar while the project builds or runs.
pub const BUSY: Color = rgb(0xca5100);
/// The status bar while the project's machine is not reached.
pub const AWAY: Color = rgb(0xa87900);
pub const ERROR: Color = rgb(0xe5514a);
pub const WARNING: Color = rgb(0xd7b46a);
/// Something runs: the Start button, a live terminal, a machine reached.
pub const RUNNING: Color = rgb(0x4ec94e);
/// The checks of a message the agent took.
pub const TAKEN: Color = rgb(0x4aa3ff);
/// The Lead's crown.
pub const GOLD: Color = rgb(0xe3b341);
/// The flask of a test machine's Lead, and its threads.
pub const TEST_MACHINE: Color = rgb(0x5fb56a);

/// The color `hex` names as `0xRRGGBB`.
pub const fn rgb(hex: u32) -> Color {
    Color::Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// How much of the accent, in hundredths, the background of a panel with the keyboard has.
const FOCUS_SHADE: u16 = 8;

/// How much white, in hundredths, a lit button of a bar has.
const LIT: u16 = 22;

/// How much white, in hundredths, the icon of one that is not lit has.
const DIMMED: u16 = 55;

/// The background `color` of a panel, as it is while the panel has the keyboard; `None` for
/// what is not one: a selection, a text field, what a program in a terminal colors.
fn focused(color: Color) -> Option<Color> {
    [BACKGROUND, SIDEBAR, CHAT].contains(&color).then(|| mixed(color, ACCENT, FOCUS_SHADE))
}

/// The background of a button of a bar colored `bar` while what it turns on and off is on.
pub fn lit(bar: Color) -> Color {
    mixed(bar, BRIGHT, LIT)
}

/// The icon of such a button while that is off.
pub fn dimmed(bar: Color) -> Color {
    mixed(bar, BRIGHT, DIMMED)
}

/// `color` with `share` hundredths of `other` in it; a color of the terminal's own as it is.
fn mixed(color: Color, other: Color, share: u16) -> Color {
    let (Color::Rgb(red, green, blue), Color::Rgb(to_red, to_green, to_blue)) = (color, other) else {
        return color;
    };
    let mix = |from: u8, to: u8| ((u16::from(from) * (100 - share) + u16::from(to) * share) / 100) as u8;
    Color::Rgb(mix(red, to_red), mix(green, to_green), mix(blue, to_blue))
}

/// Shade the panel drawn in `area` of `buffer`, which has the keyboard.
pub fn shade_focused(buffer: &mut Buffer, area: Rect) {
    for position in area.intersection(buffer.area).positions() {
        let cell = &mut buffer[position];
        cell.bg = focused(cell.bg).unwrap_or(cell.bg);
    }
}

/// Which colors the terminal draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colors {
    Any,
    /// The 256 every terminal has.
    Palette,
    /// The few of Linux's own console ([`console`]).
    Console,
}

impl Colors {
    /// Those the terminal this program runs in says it draws.
    pub fn of_terminal() -> Self {
        let variable = |name: &str| std::env::var(name).unwrap_or_default();
        let term = variable("TERM");
        // A Windows console sets neither variable, and draws any color.
        if cfg!(windows) && term.is_empty() {
            return Self::Any;
        }
        Self::said_by(&term, &variable("COLORTERM"))
    }

    fn said_by(term: &str, colorterm: &str) -> Self {
        let says = |value: &str, words: &[&str]| words.iter().any(|word| value.contains(word));
        // What the shell there says of its colors may be meant for another terminal.
        if term == "linux" {
            return Self::Console;
        }
        match says(colorterm, &["truecolor", "24bit"]) || says(term, &["direct", "kitty", "ghostty", "alacritty"]) {
            true => Self::Any,
            false => Self::Palette,
        }
    }

    /// Replace the colors of `buffer` the terminal does not draw.
    pub fn limit(self, buffer: &mut Buffer) {
        match self {
            Self::Any => {}
            Self::Palette => to_palette(buffer),
            Self::Console => console::limit(buffer),
        }
    }
}

/// Replace the colors of `buffer` with the nearest of the 256 every terminal has.
fn to_palette(buffer: &mut Buffer) {
    for cell in &mut buffer.content {
        cell.fg = nearest(cell.fg);
        cell.bg = nearest(cell.bg);
    }
}

/// The nearest color of the 256-color palette: of its 6×6×6 cube, or of its grays.
fn nearest(color: Color) -> Color {
    const STEPS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let Color::Rgb(r, g, b) = color else {
        return color;
    };
    let step = |value: u8| (0..STEPS.len()).min_by_key(|&ix| STEPS[ix].abs_diff(value)).unwrap_or_default();
    let distance = |to: [u8; 3]| -> u32 { [r, g, b].iter().zip(to).map(|(from, to)| u32::from(from.abs_diff(to)).pow(2)).sum() };
    let (red, green, blue) = (step(r), step(g), step(b));
    let level = (((u32::from(r) + u32::from(g) + u32::from(b)) / 3).saturating_sub(3) / 10).min(23) as u8;
    let gray = 8 + 10 * level;
    if distance([gray; 3]) < distance([STEPS[red], STEPS[green], STEPS[blue]]) {
        return Color::Indexed(232 + level);
    }
    Color::Indexed((16 + 36 * red + 6 * green + blue) as u8)
}

#[cfg(test)]
mod tests {
    use ratatui::style::Color;

    use super::{ACTIVE, BACKGROUND, CHAT, Colors, SIDEBAR, focused, nearest, rgb};

    #[test]
    fn a_focused_panels_background_differs_in_every_terminal_and_a_selection_stays() {
        for background in [BACKGROUND, SIDEBAR, CHAT] {
            let shaded = focused(background).unwrap();
            assert_ne!(nearest(shaded), nearest(background));
        }
        assert_eq!(focused(ACTIVE), None);
    }

    #[test]
    fn linuxs_console_has_its_few_colors_whatever_the_shell_says() {
        assert_eq!(Colors::said_by("linux", "truecolor"), Colors::Console);
        assert_eq!(Colors::said_by("xterm-256color", "truecolor"), Colors::Any);
        assert_eq!(Colors::said_by("alacritty", ""), Colors::Any);
        assert_eq!(Colors::said_by("xterm-256color", ""), Colors::Palette);
    }

    #[test]
    fn the_palette_keeps_grays_gray_and_colors_colored() {
        assert_eq!(nearest(rgb(0x1e1e1e)), Color::Indexed(234));
        assert_eq!(nearest(rgb(0xffffff)), Color::Indexed(231));
        assert_eq!(nearest(rgb(0xff0000)), Color::Indexed(196));
        assert_eq!(nearest(Color::Reset), Color::Reset);
    }
}
