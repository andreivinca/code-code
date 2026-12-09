//! A terminal's view: draws the grid of one of the engine's terminals with GPUI
//! and sends it the keys typed, the pastes and the wheel. Pressing and dragging
//! selects text (double-click: words, triple-click: lines); Ctrl+C copies it
//! while there is a selection, Ctrl+Shift+C always.

mod colors;
mod keys;
mod mouse;

use std::cell::Cell as StdCell;
use std::rc::Rc;

use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor};
use code_code_core::events::TerminalId;
use code_code_core::runtime::WeakModel;
use code_code_core::terminal::{ScreenCell, SelectionUnit, Terminal, TerminalGrid, TerminalSize, palette};
use code_code_core::workspace::Workspace;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

use colors::to_hsla;
use keys::key_to_bytes;

const FONT_SIZE: f32 = 13.;
const LINE_HEIGHT: f32 = 18.;

pub struct TerminalView {
    /// The workspace that owns the terminal.
    workspace: WeakModel<Workspace>,
    id: TerminalId,
    grid: TerminalGrid,
    focus: FocusHandle,
    /// The grid's size, as last given to the terminal.
    size: TerminalSize,
    bounds: Rc<StdCell<Option<Bounds<Pixels>>>>,
    cell_width: Pixels,
    scroll_remainder: f32,
    /// Whether the left button pressed in the terminal is still down, dragging a selection.
    selecting: bool,
}

impl TerminalView {
    pub fn new(workspace: WeakModel<Workspace>, terminal: &Terminal, cx: &mut Context<Self>) -> Self {
        Self {
            workspace,
            id: terminal.id(),
            grid: terminal.grid(),
            focus: cx.focus_handle(),
            size: terminal.size(),
            bounds: Rc::new(StdCell::new(None)),
            cell_width: px(8.),
            scroll_remainder: 0.,
            selecting: false,
        }
    }

    /// Act on the terminal, while it is open.
    fn with_terminal<R>(&self, act: impl FnOnce(&Terminal) -> R) -> Option<R> {
        self.workspace.read_with(|workspace| workspace.terminal(self.id).map(act)).ok().flatten()
    }

    fn mode(&self) -> TermMode {
        self.with_terminal(Terminal::mode).unwrap_or(TermMode::empty())
    }

    /// Fit the terminal to the space it was given.
    fn resize(&mut self, size: TerminalSize) {
        self.size = size;
        let id = self.id;
        let _ = self.workspace.update(|workspace| workspace.resize_terminal(id, size));
    }

    fn paste(&self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else { return };
        self.with_terminal(|terminal| terminal.paste(&text));
    }

    /// Put the selected text on the clipboard; the selection goes.
    fn copy(&self, cx: &mut Context<Self>) {
        if let Some(text) = self.with_terminal(Terminal::selected_text).flatten() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        self.with_terminal(Terminal::clear_selection);
        cx.notify();
    }

    fn has_selection(&self) -> bool {
        self.with_terminal(Terminal::selected_text).flatten().is_some()
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let m = &keystroke.modifiers;
        if (m.control || m.platform) && keystroke.key == "v" {
            self.paste(cx);
            cx.stop_propagation();
            return;
        }
        // Without a selection Ctrl+C is the interrupt the program expects.
        if (m.control || m.platform) && keystroke.key == "c" && (m.shift || m.platform || self.has_selection()) {
            self.copy(cx);
            cx.stop_propagation();
            return;
        }
        let app_cursor = self.mode().contains(TermMode::APP_CURSOR);
        if let Some(bytes) = key_to_bytes(keystroke, app_cursor) {
            self.with_terminal(|terminal| terminal.type_bytes(bytes));
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let delta = event.delta.pixel_delta(px(LINE_HEIGHT));
        self.scroll_remainder += f32::from(delta.y) / LINE_HEIGHT;
        let lines = self.scroll_remainder.trunc() as i32;
        if lines != 0 {
            self.scroll_remainder -= lines as f32;
            let mode = self.mode();
            let bounds = self.bounds.get();
            let (column, row) = bounds.map_or((0, 0), |bounds| {
                let column = (f32::from(event.position.x - bounds.origin.x) / f32::from(self.cell_width)).floor().max(0.) as usize;
                let row = (f32::from(event.position.y - bounds.origin.y) / LINE_HEIGHT).floor().max(0.) as usize;
                (column.min(self.size.columns - 1), row.min(self.size.lines - 1))
            });
            match mouse::wheel_bytes(mode, event.modifiers, column, row, lines) {
                Some(bytes) => self.with_terminal(|terminal| terminal.write(bytes)),
                None => self.with_terminal(|terminal| terminal.scroll(lines)),
            };
            cx.notify();
        }
    }

    /// The cell under `position`, kept on the screen.
    fn cell_at(&self, position: Point<Pixels>) -> Option<ScreenCell> {
        let bounds = self.bounds.get()?;
        let x = f32::from(position.x - bounds.origin.x) / f32::from(self.cell_width);
        let y = f32::from(position.y - bounds.origin.y) / LINE_HEIGHT;
        let x = x.clamp(0., self.size.columns as f32 - 0.01);
        let row = y.floor().clamp(0., (self.size.lines - 1) as f32) as usize;
        Some(ScreenCell { row, column: x.floor() as usize, right_half: x.fract() >= 0.5 })
    }

    /// Start a selection where the left button went down: Shift extends the one there is.
    /// A double click on a build error's line also opens the file at the error.
    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let Some(cell) = self.cell_at(event.position) else { return };
        if event.modifiers.shift {
            self.with_terminal(|terminal| terminal.extend_selection(cell));
        } else {
            let unit = match event.click_count {
                1 => SelectionUnit::Character,
                2 => SelectionUnit::Word,
                _ => SelectionUnit::Line,
            };
            self.with_terminal(|terminal| terminal.start_selection(cell, unit));
        }
        self.selecting = true;
        cx.notify();
        if event.click_count >= 2 {
            self.open_diagnostic(cell.row);
        }
    }

    /// Open the file at the build error on screen row `row`, if it shows one.
    fn open_diagnostic(&self, row: usize) {
        let Some(line) = self.with_terminal(|terminal| terminal.screen_line(row as i32)).flatten() else { return };
        let _ = self.workspace.update(|workspace| {
            if let Some(d) = workspace.diagnostic_in(&line) {
                workspace.open_at(&d.file, d.line, d.column);
            }
        });
    }

    /// The pointer moved with the left button down: the selection follows it,
    /// and the output scrolls while it is above or below the terminal.
    fn drag_selection(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.selecting {
            return;
        }
        let Some(bounds) = self.bounds.get() else { return };
        if position.y < bounds.top() {
            self.with_terminal(|terminal| terminal.scroll(1));
        } else if position.y > bounds.bottom() {
            self.with_terminal(|terminal| terminal.scroll(-1));
        }
        if let Some(cell) = self.cell_at(position) {
            self.with_terminal(|terminal| terminal.extend_selection(cell));
        }
        cx.notify();
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (default_fg, default_bg) = (theme.foreground, theme.background);
        let font = gpui_kit::font(theme.mono_font_family.clone());
        let font_id = window.text_system().resolve_font(&font);
        self.cell_width = window.text_system().advance(font_id, px(FONT_SIZE), 'm').map(|s| s.width).unwrap_or(px(8.));

        // Fit the grid to the space measured on the previous frame.
        if let Some(bounds) = self.bounds.get() {
            let columns = (f32::from(bounds.size.width) / f32::from(self.cell_width)).floor().max(2.) as usize;
            let lines = (f32::from(bounds.size.height) / LINE_HEIGHT).floor().max(1.) as usize;
            if columns != self.size.columns || lines != self.size.lines {
                self.resize(TerminalSize { columns, lines, cell_width: f32::from(self.cell_width) as u16, cell_height: LINE_HEIGHT as u16 });
            }
        }

        let focused = self.focus.is_focused(window);
        let selection_bg = theme.selection;
        let mut rows: Vec<(String, Vec<TextRun>)> = vec![(String::new(), Vec::new()); self.size.lines];
        {
            let term = self.grid.lock();
            let content = term.renderable_content();
            let colors = content.colors;
            let resolve = |color: Color, fg: bool| -> Hsla {
                match color {
                    Color::Spec(rgb) => to_hsla(rgb),
                    Color::Indexed(i) => to_hsla(colors[i as usize].unwrap_or_else(|| palette(i as usize))),
                    Color::Named(named) => {
                        let ix = named as usize;
                        if ix < 16 {
                            to_hsla(colors[ix].unwrap_or_else(|| palette(ix)))
                        } else if matches!(named, NamedColor::Background) {
                            colors[ix].map(to_hsla).unwrap_or(default_bg)
                        } else if fg || matches!(named, NamedColor::Foreground) {
                            colors[ix].map(to_hsla).unwrap_or(default_fg)
                        } else {
                            default_bg
                        }
                    }
                }
            };
            let selection = content.selection;
            let cursor = content.cursor;
            let show_cursor = cursor.shape != CursorShape::Hidden;
            let offset = content.display_offset as i32;
            for indexed in content.display_iter {
                let row = (indexed.point.line.0 + offset) as usize;
                let Some((text, runs)) = rows.get_mut(row) else { continue };
                let cell = indexed.cell;
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                let mut fg = resolve(cell.fg, true);
                let mut bg = resolve(cell.bg, false);
                if cell.flags.contains(Flags::INVERSE) {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if cell.flags.contains(Flags::DIM) {
                    fg = fg.opacity(0.7);
                }
                if selection.is_some_and(|range| range.contains(indexed.point)) {
                    bg = selection_bg;
                }
                let at_cursor = show_cursor && indexed.point == cursor.point;
                if at_cursor && focused {
                    fg = default_bg;
                    bg = default_fg;
                }
                let ch = if cell.flags.contains(Flags::HIDDEN) || cell.c == '\0' { ' ' } else { cell.c };
                let mut run_font = font.clone();
                if cell.flags.contains(Flags::BOLD) {
                    run_font.weight = FontWeight::BOLD;
                }
                if cell.flags.contains(Flags::ITALIC) {
                    run_font.style = FontStyle::Italic;
                }
                let background = (bg != default_bg).then_some(bg);
                let underline = (cell.flags.intersects(Flags::ALL_UNDERLINES) || (at_cursor && !focused))
                    .then(|| UnderlineStyle { thickness: px(1.), color: Some(fg), wavy: false });
                let len = ch.len_utf8();
                text.push(ch);
                match runs.last_mut() {
                    Some(last) if last.color == fg && last.background_color == background && last.font == run_font && last.underline == underline => {
                        last.len += len
                    }
                    _ => runs.push(TextRun { len, font: run_font, color: fg, background_color: background, underline, strikethrough: None }),
                }
            }
        }

        let bounds = self.bounds.clone();
        let view = cx.entity().downgrade();
        div()
            .id("terminal")
            .key_context("Terminal")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(default_bg)
            .px_1()
            .on_key_down(cx.listener(Self::on_key_down))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .child(
                canvas(move |b, _, _| bounds.set(Some(b)), move |_, _, window, _| track_selection_drag(view, window))
                    .absolute()
                    .size_full(),
            )
            .children(rows.into_iter().map(|(text, runs)| {
                let element: AnyElement = if text.is_empty() {
                    div().h(px(LINE_HEIGHT)).into_any_element()
                } else {
                    div()
                        .h(px(LINE_HEIGHT))
                        .text_size(px(FONT_SIZE))
                        .line_height(px(LINE_HEIGHT))
                        .whitespace_nowrap()
                        .child(StyledText::new(text).with_runs(runs))
                        .into_any_element()
                };
                element
            }))
    }
}

/// Follow a selection drag anywhere in the window, so it keeps going (and scrolls)
/// past the terminal's edges, until the left button comes up.
fn track_selection_drag(view: WeakEntity<TerminalView>, window: &mut Window) {
    let dragged = view.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
        if phase == DispatchPhase::Bubble && event.pressed_button == Some(MouseButton::Left) {
            let _ = dragged.update(cx, |this, cx| this.drag_selection(event.position, cx));
        }
    });
    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
        if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
            let _ = view.update(cx, |this, _| this.selecting = false);
        }
    });
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
