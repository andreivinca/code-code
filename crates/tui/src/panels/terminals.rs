//! The terminals of the bottom panel: their tabs, their screens, and the keys and mouse
//! their programs hear.

use alacritty_terminal::term::TermMode;
use code_code_core::events::TerminalId;
use code_code_core::handle::WorkspaceHandle;
use code_code_core::terminal::{CellStyle, Exit, ScreenCell, ScreenColor, ScreenRun, TerminalKind, TerminalScreen, TerminalSize};
use code_code_core::workspace::{Command, TerminalTab, WorkspaceState};
use code_code_tui_kit::theme;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};

use crate::app::Action;
use crate::layout::Panel;
use crate::ui::{Painter, Spot, text};

/// Draw the tabs of the bottom panel of `state` in the row `area`.
pub fn draw_tabs(painter: &mut Painter, area: Rect, state: &dyn WorkspaceState, has_keyboard: bool) {
    painter.fill(area, theme::SIDEBAR);
    let mut x = area.x;
    let debug_shown = state.debug_tab_shown();
    if state.is_debugging() {
        x += painter.button(x, area.y, " ◉ Debug ", tab_style(theme::MUTED, debug_shown, has_keyboard), Action::send(Command::ShowDebugTab));
    }
    let tabs = state.terminal_tabs();
    let close_panel = painter.button_before(area.right(), area.y, " × ", theme::MUTED, Action::Toggle(Panel::Bottom));
    for (ix, tab) in tabs.iter().enumerate() {
        let active = !debug_shown && tabs.active_index() == Some(ix);
        let label = format!(" {} {} ", mark_of(tab), text::fit(&tab.title, 28));
        if x + text::width(&label) as u16 + 5 > close_panel {
            break;
        }
        x += painter.button(x, area.y, &label, tab_style(color_of(tab), active, has_keyboard), Action::send(Command::SelectTerminalTab { ix }));
        if active {
            x += painter.button(x, area.y, "× ", tab_style(theme::MUTED, true, false), Action::send(Command::CloseTerminal { id: tab.id }));
        }
    }
    painter.button(x, area.y, " + ", theme::MUTED, Action::send(Command::NewTerminalTab));
}

fn tab_style(color: Color, active: bool, has_keyboard: bool) -> Style {
    match (active, has_keyboard) {
        (true, true) => Style::new().fg(theme::ACCENT).bg(theme::BACKGROUND).add_modifier(Modifier::BOLD),
        (true, false) => Style::new().fg(theme::BRIGHT).bg(theme::BACKGROUND),
        (false, _) => Style::new().fg(color),
    }
}

fn mark_of(tab: &TerminalTab) -> &'static str {
    match tab.kind {
        TerminalKind::Shell => "❯",
        TerminalKind::Build => "⚙",
        TerminalKind::Run(_) => "▶",
        TerminalKind::Tests => "⚗",
    }
}

/// The color of a tab: green while what F5 started runs, red once it failed.
fn color_of(tab: &TerminalTab) -> Color {
    match tab.exit {
        None if tab.kind != TerminalKind::Shell => theme::RUNNING,
        Some(Exit::Code(code)) if code != 0 => theme::ERROR,
        _ => theme::MUTED,
    }
}

/// The size terminal `tab` is to have to fill `area`, when it has another.
pub fn resize(tab: &TerminalTab, area: Rect) -> Option<TerminalSize> {
    let size = TerminalSize { columns: usize::from(area.width), lines: usize::from(area.height), ..tab.size };
    (size != tab.size && size.columns > 1 && size.lines > 0).then_some(size)
}

/// Draw `screen` of terminal `id` in `area`, with its caret while it has the keyboard.
pub fn draw_screen(painter: &mut Painter, area: Rect, id: TerminalId, screen: &TerminalScreen, has_keyboard: bool) {
    painter.hits.add(area, Spot::Terminal(id));
    for (row, line) in screen.lines.iter().take(usize::from(area.height)).enumerate() {
        let line_area = Rect { y: area.y + row as u16, height: 1, ..area };
        let (mut at, mut byte) = (0, 0);
        for run in &line.runs {
            let part = &line.text[byte..byte + run.len];
            byte += run.len;
            if run.style.cursor && has_keyboard && at < usize::from(area.width) {
                painter.caret = Some(Position { x: area.x + at as u16, y: line_area.y });
            }
            at = painter.cells_from(line_area, 0, at, part, style_of(run));
        }
    }
    if screen.scrolled_back > 0 {
        let first = screen.history - screen.scrolled_back;
        painter.scrollbar(area, first, screen.history + screen.lines.len());
    }
}

fn style_of(run: &ScreenRun) -> Style {
    let CellStyle { bold, italic, underline, dim, selected, .. } = run.style;
    let color = |color: ScreenColor| match color {
        ScreenColor::Foreground => theme::FOREGROUND,
        ScreenColor::Background => theme::BACKGROUND,
        ScreenColor::Rgb(r, g, b) => Color::Rgb(r, g, b),
    };
    let background = match selected {
        true => theme::SELECTION,
        false => color(run.bg),
    };
    let modifiers = [(bold, Modifier::BOLD), (italic, Modifier::ITALIC), (underline, Modifier::UNDERLINED), (dim, Modifier::DIM)];
    let modifiers = modifiers.into_iter().filter(|(on, _)| *on).fold(Modifier::empty(), |all, (_, modifier)| all | modifier);
    Style::new().fg(color(run.fg)).bg(background).add_modifier(modifiers)
}

/// The cell of the terminal drawn in `area` at `position`, or the nearest one.
pub fn cell_at(area: Rect, position: Position) -> ScreenCell {
    let row = position.y.clamp(area.y, area.bottom().saturating_sub(1)) - area.y;
    let column = position.x.clamp(area.x, area.right().saturating_sub(1)) - area.x;
    ScreenCell { row: usize::from(row), column: usize::from(column), right_half: false }
}

/// The modes the program of terminal `id` set.
pub fn mode_of(workspace: &WorkspaceHandle, id: TerminalId) -> TermMode {
    workspace.read().terminal_screen(id).map(|screen| TermMode::from_bits_truncate(screen.mode)).unwrap_or_default()
}

/// What Shift, Alt and Ctrl add to the code of a mouse button.
fn mouse_modifiers(modifiers: KeyModifiers) -> u8 {
    8 * u8::from(modifiers.contains(KeyModifiers::ALT)) + 16 * u8::from(modifiers.contains(KeyModifiers::CONTROL))
}

/// The report of button `code` at the pointer, for the program of the terminal in `area`.
fn mouse_report(mode: TermMode, code: u8, mouse: MouseEvent, area: Rect, released: bool) -> Vec<u8> {
    let cell = cell_at(area, Position { x: mouse.column, y: mouse.row });
    if mode.contains(TermMode::SGR_MOUSE) {
        let end = match released {
            true => 'm',
            false => 'M',
        };
        return format!("\x1b[<{code};{};{}{end}", cell.column + 1, cell.row + 1).into_bytes();
    }
    // The first form of the report has no room for more than 223 columns or rows, and
    // calls every release button 3.
    let (Ok(column), Ok(row)) = (u8::try_from(cell.column + 33), u8::try_from(cell.row + 33)) else {
        return Vec::new();
    };
    let code = match released {
        true => 3,
        false => code,
    };
    vec![0x1b, b'[', b'M', code + 32, column, row]
}

/// What the program hears of a press, drag or release of the left button; `None` when it
/// did not ask to, or Shift keeps the button for selecting.
pub fn mouse_bytes(mode: TermMode, mouse: MouseEvent, area: Rect) -> Option<Vec<u8>> {
    if !mode.intersects(TermMode::MOUSE_MODE) || mouse.modifiers.contains(KeyModifiers::SHIFT) {
        return None;
    }
    let modifiers = mouse_modifiers(mouse.modifiers);
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => Some(mouse_report(mode, modifiers, mouse, area, false)),
        MouseEventKind::Up(MouseButton::Left) => Some(mouse_report(mode, modifiers, mouse, area, true)),
        MouseEventKind::Drag(MouseButton::Left) if mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) => Some(mouse_report(mode, 32 + modifiers, mouse, area, false)),
        _ => None,
    }
}

/// What the program hears of the wheel scrolling `rows` down (up when negative); `None`
/// leaves it to the terminal's own scrollback.
pub fn wheel_bytes(mode: TermMode, mouse: MouseEvent, area: Rect, rows: isize) -> Option<Vec<u8>> {
    if mouse.modifiers.contains(KeyModifiers::SHIFT) {
        return None;
    }
    if mode.intersects(TermMode::MOUSE_MODE) {
        let wheel = 64 + u8::from(rows > 0) + mouse_modifiers(mouse.modifiers);
        return Some(mouse_report(mode, wheel, mouse, area, false));
    }
    if !mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
        return None;
    }
    let key = match rows > 0 {
        true => KeyCode::Down,
        false => KeyCode::Up,
    };
    let bytes = key_bytes(KeyEvent::new(key, KeyModifiers::NONE), mode.contains(TermMode::APP_CURSOR))?;
    Some(bytes.repeat(rows.unsigned_abs()))
}

/// The bytes a terminal's program expects for `key`; `app_cursor` is the mode it chose for
/// the arrow keys.
pub fn key_bytes(key: KeyEvent, app_cursor: bool) -> Option<Vec<u8>> {
    let held = |modifier: KeyModifiers| key.modifiers.contains(modifier);
    let (shift, alt, ctrl) = (held(KeyModifiers::SHIFT), held(KeyModifiers::ALT), held(KeyModifiers::CONTROL));
    let modifier = 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(ctrl);
    let cursor = |code: char| match (modifier, app_cursor) {
        (1, true) => format!("\x1bO{code}").into_bytes(),
        (1, false) => format!("\x1b[{code}").into_bytes(),
        _ => format!("\x1b[1;{modifier}{code}").into_bytes(),
    };
    let numbered = |number: u8| match modifier {
        1 => format!("\x1b[{number}~").into_bytes(),
        _ => format!("\x1b[{number};{modifier}~").into_bytes(),
    };
    let bytes = match key.code {
        KeyCode::Enter if shift || ctrl => format!("\x1b[13;{modifier}u").into_bytes(),
        KeyCode::Enter if alt => b"\x1b\r".to_vec(),
        KeyCode::Enter => b"\r".to_vec(),
        KeyCode::Backspace if ctrl => b"\x08".to_vec(),
        KeyCode::Backspace if alt => b"\x1b\x7f".to_vec(),
        KeyCode::Backspace => b"\x7f".to_vec(),
        KeyCode::Tab => b"\t".to_vec(),
        KeyCode::BackTab => b"\x1b[Z".to_vec(),
        KeyCode::Esc => b"\x1b".to_vec(),
        KeyCode::Up => cursor('A'),
        KeyCode::Down => cursor('B'),
        KeyCode::Right => cursor('C'),
        KeyCode::Left => cursor('D'),
        KeyCode::Home => cursor('H'),
        KeyCode::End => cursor('F'),
        KeyCode::Insert => numbered(2),
        KeyCode::Delete => numbered(3),
        KeyCode::PageUp => numbered(5),
        KeyCode::PageDown => numbered(6),
        KeyCode::F(number @ 1..=4) if modifier == 1 => vec![0x1b, b'O', b'O' + number],
        KeyCode::F(number @ 1..=4) => format!("\x1b[1;{modifier}{}", char::from(b'O' + number)).into_bytes(),
        KeyCode::F(number @ 5..=12) => numbered([15, 17, 18, 19, 20, 21, 23, 24][usize::from(number) - 5]),
        KeyCode::Char(c) if ctrl => control_byte(c).map(|byte| with_alt(&[byte], alt))?,
        KeyCode::Char(c) => with_alt(c.encode_utf8(&mut [0; 4]).as_bytes(), alt),
        _ => return None,
    };
    Some(bytes)
}

/// `bytes`, after the escape that says Alt was held.
fn with_alt(bytes: &[u8], alt: bool) -> Vec<u8> {
    match alt {
        true => [b"\x1b", bytes].concat(),
        false => bytes.to_vec(),
    }
}

/// The control character Ctrl makes of `c`.
fn control_byte(c: char) -> Option<u8> {
    match c.to_ascii_lowercase() {
        ' ' | '@' | '`' => Some(0),
        c @ 'a'..='z' => Some(c as u8 - b'a' + 1),
        '[' => Some(0x1b),
        '\\' | '4' => Some(0x1c),
        ']' | '5' => Some(0x1d),
        '^' | '6' => Some(0x1e),
        '_' | '/' | '7' => Some(0x1f),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(code: KeyCode, modifiers: KeyModifiers) -> Vec<u8> {
        key_bytes(KeyEvent::new(code, modifiers), false).unwrap()
    }

    fn mouse(kind: MouseEventKind) -> MouseEvent {
        MouseEvent { kind, column: 14, row: 7, modifiers: KeyModifiers::NONE }
    }

    #[test]
    fn keys_are_what_a_terminal_sends() {
        assert_eq!(bytes(KeyCode::Char('c'), KeyModifiers::CONTROL), b"\x03");
        assert_eq!(bytes(KeyCode::Char('b'), KeyModifiers::ALT), b"\x1bb");
        assert_eq!(bytes(KeyCode::Left, KeyModifiers::CONTROL), b"\x1b[1;5D");
        assert_eq!(bytes(KeyCode::F(1), KeyModifiers::NONE), b"\x1bOP");
        assert_eq!(bytes(KeyCode::F(12), KeyModifiers::NONE), b"\x1b[24~");
        assert_eq!(bytes(KeyCode::Enter, KeyModifiers::SHIFT), b"\x1b[13;2u");
        assert_eq!(key_bytes(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE), true).unwrap(), b"\x1bOA");
    }

    #[test]
    fn programs_that_ask_for_the_mouse_get_it_and_others_do_not() {
        let area = Rect::new(10, 5, 80, 20);
        let press = mouse(MouseEventKind::Down(MouseButton::Left));
        let mode = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        assert_eq!(mouse_bytes(TermMode::default(), press, area), None);
        assert_eq!(mouse_bytes(mode, press, area).unwrap(), b"\x1b[<0;5;3M");
        assert_eq!(mouse_bytes(mode, mouse(MouseEventKind::Up(MouseButton::Left)), area).unwrap(), b"\x1b[<0;5;3m");
        assert_eq!(wheel_bytes(mode, press, area, -3).unwrap(), b"\x1b[<64;5;3M");
        assert_eq!(wheel_bytes(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL, press, area, 2).unwrap(), b"\x1b[B\x1b[B");
        assert_eq!(wheel_bytes(TermMode::default(), press, area, 3), None);
    }
}
