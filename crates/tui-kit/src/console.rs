//! The colors on Linux's own console, the screen of a machine without a desktop. It has 16,
//! the first 8 of them for backgrounds too, and draws any other background so dark that
//! those of the panels and of what is selected are all black. Which 16 it has can be told,
//! so these are the nearest to the theme's.

use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};

/// How many of the colors can be a background: the first ones.
const BACKGROUNDS: usize = 8;

/// The colors the console is told to have, as `0xRRGGBB`.
const PALETTE: [u32; 16] = [
    // The panels, the one with the keyboard, what is raised from them, the composer and the
    // agent's work, what is selected, the status bar, the same in alarm, the active row.
    0x1c1c1c, 0x26232f, 0x29292b, 0x3a3652, 0x264f78, 0x5b4fa8, 0xa87900, 0x3f3f46,
    // Muted text, red, green, yellow, blue, the accent, teal, text.
    0x9d9d9d, 0xe5514a, 0x4ec94e, 0xd7b46a, 0x6fa8dc, 0x8f7fe5, 0x4ec9b0, 0xe4e4e4,
];

/// The place of muted text in the palette.
const MUTED: u8 = 8;
/// The place of text in the palette.
const TEXT: u8 = 15;

/// What gives the console its own colors back.
pub const RESET_PALETTE: &str = "\x1b]R";

/// What tells the console to have the colors [`limit`] uses.
pub fn set_palette() -> String {
    PALETTE.iter().enumerate().map(|(ix, color)| format!("\x1b]P{ix:x}{color:06x}")).collect()
}

/// Replace the colors of `buffer` with those the console has. Its styles go: it shows them
/// by other colors.
pub fn limit(buffer: &mut Buffer) {
    for cell in &mut buffer.content {
        let background = nearest(cell.bg, &PALETTE[..BACKGROUNDS]).unwrap_or_default();
        let text = nearest(cell.fg, &PALETTE).unwrap_or(TEXT);
        cell.bg = Color::Indexed(background);
        cell.fg = Color::Indexed(match text == background {
            true => MUTED,
            false => text,
        });
        cell.modifier = Modifier::empty();
    }
}

/// The place in `palette` of the color nearest to `color`; `None` for the terminal's own.
fn nearest(color: Color, palette: &[u32]) -> Option<u8> {
    let Color::Rgb(red, green, blue) = color else {
        return None;
    };
    let distance = |color: u32| -> u32 {
        let [_, to_red, to_green, to_blue] = color.to_be_bytes();
        [(red, to_red), (green, to_green), (blue, to_blue)].iter().map(|(from, to)| u32::from(from.abs_diff(*to)).pow(2)).sum()
    };
    (0..palette.len()).min_by_key(|&ix| distance(palette[ix])).map(|ix| ix as u8)
}

#[cfg(test)]
mod tests {
    use ratatui::layout::Rect;
    use ratatui::style::Style;

    use super::*;
    use crate::theme;

    /// The colors `text` on `background` has on the console, in a panel with the keyboard
    /// when `focused`.
    fn drawn(text: Color, background: Color, focused: bool) -> (Color, Color) {
        let area = Rect::new(0, 0, 1, 1);
        let mut buffer = Buffer::empty(area);
        buffer.set_style(area, Style::new().fg(text).bg(background));
        if focused {
            theme::shade_focused(&mut buffer, area);
        }
        limit(&mut buffer);
        (buffer[(0, 0)].fg, buffer[(0, 0)].bg)
    }

    #[test]
    fn what_stands_out_in_a_panel_does_on_the_console() {
        for panel in [theme::BACKGROUND, theme::SIDEBAR, theme::CHAT] {
            for focused in [false, true] {
                let (_, behind) = drawn(theme::FOREGROUND, panel, focused);
                for over in [theme::SELECTION, theme::ACTIVE, theme::HOVER, theme::POPOVER, theme::INPUT, theme::COMPOSER, theme::TITLE_BAR, theme::STATUS, theme::BUSY, theme::AWAY] {
                    assert_ne!(drawn(theme::FOREGROUND, over, focused).1, behind, "{over:?} on {panel:?}, focused: {focused}");
                }
            }
            assert_ne!(drawn(theme::FOREGROUND, panel, true).1, drawn(theme::FOREGROUND, panel, false).1);
        }
    }

    #[test]
    fn text_is_never_the_color_behind_it() {
        for background in [theme::BACKGROUND, theme::ACTIVE, theme::SELECTION, theme::STATUS] {
            for text in [background, theme::FAINT, theme::MUTED, theme::BRIGHT, Color::Reset] {
                let (text, background) = drawn(text, background, false);
                assert_ne!(text, background);
            }
        }
    }

    #[test]
    fn the_console_is_told_each_color() {
        assert!(set_palette().starts_with("\x1b]P01c1c1c\x1b]P126232f"));
        assert!(set_palette().ends_with("\x1b]Pfe4e4e4"));
    }
}
