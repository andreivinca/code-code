//! What a terminal shows, as plain data: the rows on screen with their colors and
//! styles, the selection and the caret marked on them. Frontends draw it, here or
//! on another machine, without reaching into the emulator.

use alacritty_terminal::grid::Dimensions as _;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor};
use serde::{Deserialize, Serialize};

use super::{Terminal, palette};

/// The screen of a terminal as it is shown now (scrolled back or not).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TerminalScreen {
    /// One per row of the screen, from the top.
    pub lines: Vec<ScreenLine>,
    /// The modes the program set ([`alacritty_terminal::term::TermMode`] bits).
    pub mode: u32,
    /// How many lines of output are kept above the screen (none on the alternate screen).
    pub history: usize,
    /// How many lines the view is scrolled back from the bottom.
    pub scrolled_back: usize,
}

/// A row of the screen: its text and the runs of cells drawn alike.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ScreenLine {
    pub text: String,
    pub runs: Vec<ScreenRun>,
}

/// Cells drawn alike, `len` bytes of the row's text.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScreenRun {
    pub len: usize,
    pub fg: ScreenColor,
    pub bg: ScreenColor,
    pub style: CellStyle,
}

/// A cell's color: one the program chose, or the frontend's own foreground or background.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScreenColor {
    Foreground,
    Background,
    Rgb(u8, u8, u8),
}

/// How a cell is drawn beyond its colors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CellStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub dim: bool,
    /// The cell is in the selection.
    pub selected: bool,
    /// The caret is on the cell.
    pub cursor: bool,
}

impl Terminal {
    /// What the terminal shows now.
    pub fn screen(&self) -> TerminalScreen {
        let term = self.term.lock();
        let content = term.renderable_content();
        let colors = content.colors;
        let resolve = |color: Color, fg: bool| -> ScreenColor {
            let rgb = |c: alacritty_terminal::vte::ansi::Rgb| ScreenColor::Rgb(c.r, c.g, c.b);
            match color {
                Color::Spec(c) => rgb(c),
                Color::Indexed(i) => rgb(colors[i as usize].unwrap_or_else(|| palette(i as usize))),
                Color::Named(named) => {
                    let ix = named as usize;
                    if ix < 16 {
                        rgb(colors[ix].unwrap_or_else(|| palette(ix)))
                    } else if matches!(named, NamedColor::Background) {
                        colors[ix].map_or(ScreenColor::Background, rgb)
                    } else if fg || matches!(named, NamedColor::Foreground) {
                        colors[ix].map_or(ScreenColor::Foreground, rgb)
                    } else {
                        ScreenColor::Background
                    }
                }
            }
        };
        let mut lines = vec![ScreenLine::default(); self.size.lines];
        let selection = content.selection;
        let cursor = content.cursor;
        let show_cursor = cursor.shape != CursorShape::Hidden;
        let offset = content.display_offset as i32;
        for indexed in content.display_iter {
            let row = (indexed.point.line.0 + offset) as usize;
            let Some(line) = lines.get_mut(row) else {
                continue;
            };
            let cell = indexed.cell;
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let (mut fg, mut bg) = (resolve(cell.fg, true), resolve(cell.bg, false));
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            let style = CellStyle {
                bold: cell.flags.contains(Flags::BOLD),
                italic: cell.flags.contains(Flags::ITALIC),
                underline: cell.flags.intersects(Flags::ALL_UNDERLINES),
                dim: cell.flags.contains(Flags::DIM),
                selected: selection.is_some_and(|range| range.contains(indexed.point)),
                cursor: show_cursor && indexed.point == cursor.point,
            };
            let ch = if cell.flags.contains(Flags::HIDDEN) || cell.c == '\0' {
                ' '
            } else {
                cell.c
            };
            let len = ch.len_utf8();
            line.text.push(ch);
            match line.runs.last_mut() {
                Some(last) if last.fg == fg && last.bg == bg && last.style == style => last.len += len,
                _ => line.runs.push(ScreenRun { len, fg, bg, style }),
            }
        }
        TerminalScreen { lines, mode: term.mode().bits(), history: term.grid().history_size(), scrolled_back: offset as usize }
    }
}
