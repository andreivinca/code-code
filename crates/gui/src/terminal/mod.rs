//! A terminal's view: draws what one of a workspace's terminals shows (its
//! [`TerminalScreen`]) with GPUI and sends it the keys typed, the pastes and the
//! wheel. Pressing and dragging selects text (double-click: words, triple-click:
//! lines); Ctrl+C copies it while there is a selection, Ctrl+Shift+C always.
//!
//! A terminal several windows show (another machine's, say) has one grid: the last
//! view to fit it sizes it. The others offer to fit it to themselves again.

mod blocks;
mod colors;
mod keys;
mod mouse;
mod scrollbar;

use std::cell::Cell as StdCell;
use std::rc::Rc;

use alacritty_terminal::term::TermMode;
use code_code_core::events::TerminalId;
use code_code_core::handle::WeakWorkspaceHandle;
use code_code_core::terminal::{ScreenCell, SelectionUnit, TerminalScreen, TerminalSize};
use code_code_core::workspace::{Command, Reply, TerminalAction, TerminalTab};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::Sizable as _;
use gpui_kit::*;

use crate::theme;
use colors::to_hsla;
use keys::key_to_bytes;
use scrollbar::TerminalScroll;

/// The key context of a focused terminal, which takes Tab and Shift+Tab as input
/// instead of moving focus.
pub const KEY_CONTEXT: &str = "Terminal";

const LINE_HEIGHT: f32 = 18.;

pub struct TerminalView {
    /// The workspace that owns the terminal.
    workspace: WeakWorkspaceHandle,
    id: TerminalId,
    focus: FocusHandle,
    /// The modes the program set, as last drawn: how keys and the wheel are sent.
    mode: TermMode,
    /// Whether text was selected, as last drawn.
    has_selection: bool,
    /// The size that fits the space this view has, as last measured; given to the
    /// terminal whenever it changes.
    fit: TerminalSize,
    /// The terminal's grid, as last drawn: as the view that fitted it last made it.
    grid: TerminalSize,
    /// The grid's size when this view last gave it its fit: while the grid still has
    /// it, the new size is on its way.
    fitted_over: Option<TerminalSize>,
    bounds: Rc<StdCell<Option<Bounds<Pixels>>>>,
    cell_width: Pixels,
    scroll_remainder: f32,
    /// Whether the left button pressed in the terminal is still down, dragging a selection.
    selecting: bool,
    /// What the scrollbar shows and scrolls.
    scroll: TerminalScroll,
}

impl TerminalView {
    pub fn new(workspace: WeakWorkspaceHandle, tab: &TerminalTab, cx: &mut Context<Self>) -> Self {
        let bounds = Rc::new(StdCell::new(None));
        let scroll = TerminalScroll::new(workspace.clone(), tab.id, bounds.clone(), px(LINE_HEIGHT));
        Self {
            workspace,
            id: tab.id,
            focus: cx.focus_handle(),
            mode: TermMode::empty(),
            has_selection: false,
            fit: TerminalSize::default(),
            grid: TerminalSize::default(),
            fitted_over: None,
            bounds,
            cell_width: px(8.),
            scroll_remainder: 0.,
            selecting: false,
            scroll,
        }
    }

    /// Do `action` to the terminal; the answer comes with the returned task.
    fn act(&self, action: TerminalAction, cx: &mut Context<Self>) -> Task<Option<Reply>> {
        let Some(workspace) = self.workspace.upgrade() else {
            return Task::ready(None);
        };
        let pending = workspace.send(Command::Terminal { id: self.id, action });
        cx.spawn(async move |_, _| pending.await.ok())
    }

    /// Do `action` to the terminal, whatever it answers.
    fn tell(&self, action: TerminalAction, cx: &mut Context<Self>) {
        self.act(action, cx).detach();
    }

    /// What the terminal shows now.
    fn screen(&self) -> TerminalScreen {
        self.workspace.upgrade().and_then(|workspace| workspace.read().terminal_screen(self.id)).unwrap_or_default()
    }

    /// The terminal's grid now; `None` once the terminal is gone.
    fn current_grid(&self) -> Option<TerminalSize> {
        let workspace = self.workspace.upgrade()?;
        let workspace = workspace.read();
        let panel = workspace.terminal_tabs().iter().find(|tab| tab.id == self.id).map(|tab| tab.size);
        panel.or_else(|| workspace.chat_terminals().into_iter().find(|chat| chat.tab.id == self.id).map(|chat| chat.tab.size))
    }

    /// Fit the terminal to the space this view has: `fit`, just measured.
    fn resize(&mut self, fit: TerminalSize, cx: &mut Context<Self>) {
        self.fit = fit;
        self.fit_here(cx);
    }

    /// Size the terminal for this view again, after another view sized it for itself.
    fn fit_here(&mut self, cx: &mut Context<Self>) {
        self.fitted_over = self.current_grid();
        self.tell(TerminalAction::Resize(self.fit), cx);
        cx.notify();
    }

    /// Whether another view sized the terminal since this one did, for a grid this
    /// view does not fit.
    fn sized_elsewhere(&self) -> bool {
        let same = |a: TerminalSize, b: TerminalSize| a.columns == b.columns && a.lines == b.lines;
        !same(self.grid, self.fit) && self.fitted_over.is_none_or(|over| !same(self.grid, over))
    }

    /// Paste the clipboard's text; without text, its image, as a file the program can read.
    fn paste(&self, cx: &mut Context<Self>) {
        let Some(clipboard) = cx.read_from_clipboard() else {
            return;
        };
        if let Some(text) = clipboard.text() {
            self.tell(TerminalAction::Paste(text), cx);
            return;
        }
        let image = clipboard.entries().iter().find_map(|entry| match entry {
            ClipboardEntry::Image(image) => Some(image),
            _ => None,
        });
        if let Some(image) = image {
            let action = TerminalAction::PasteImage { bytes: image.bytes.clone(), extension: image.format.extension().to_string() };
            self.tell(action, cx);
        }
    }

    /// Put the selected text on the clipboard; the selection goes.
    fn copy(&self, cx: &mut Context<Self>) {
        let selected = self.act(TerminalAction::SelectedText, cx);
        self.tell(TerminalAction::ClearSelection, cx);
        cx.spawn(async move |_, cx| {
            if let Some(Reply::Text(Some(text))) = selected.await {
                cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(text)));
            }
        })
        .detach();
        cx.notify();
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
        if (m.control || m.platform) && keystroke.key == "c" && (m.shift || m.platform || self.has_selection) {
            self.copy(cx);
            cx.stop_propagation();
            return;
        }
        let app_cursor = self.mode.contains(TermMode::APP_CURSOR);
        if let Some(bytes) = key_to_bytes(keystroke, app_cursor) {
            self.tell(TerminalAction::Type(bytes), cx);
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
            let (column, row) = self.cell_at(event.position).map_or((0, 0), |cell| (cell.column, cell.row));
            let action = match mouse::wheel_bytes(self.mode, event.modifiers, column, row, lines) {
                Some(bytes) => TerminalAction::Write(bytes),
                None => TerminalAction::Scroll(lines),
            };
            self.tell(action, cx);
            cx.notify();
        }
    }

    /// The cell under `position`, kept on the screen.
    fn cell_at(&self, position: Point<Pixels>) -> Option<ScreenCell> {
        let bounds = self.bounds.get()?;
        let x = f32::from(position.x - bounds.origin.x) / f32::from(self.cell_width);
        let y = f32::from(position.y - bounds.origin.y) / LINE_HEIGHT;
        let x = x.clamp(0., self.grid.columns as f32 - 0.01);
        let row = y.floor().clamp(0., (self.grid.lines - 1) as f32) as usize;
        Some(ScreenCell { row, column: x.floor() as usize, right_half: x.fract() >= 0.5 })
    }

    /// Start a selection where the left button went down: Shift extends the one there is.
    /// A double click on a build error's line also opens the file at the error.
    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let Some(cell) = self.cell_at(event.position) else {
            return;
        };
        if event.modifiers.shift {
            self.tell(TerminalAction::ExtendSelection(cell), cx);
        } else {
            let unit = match event.click_count {
                1 => SelectionUnit::Character,
                2 => SelectionUnit::Word,
                _ => SelectionUnit::Line,
            };
            self.tell(TerminalAction::StartSelection { at: cell, unit }, cx);
        }
        self.selecting = true;
        cx.notify();
        if event.click_count >= 2 {
            self.tell(TerminalAction::OpenDiagnostic { row: cell.row }, cx);
        }
    }

    /// The pointer moved with the left button down: the selection follows it,
    /// and the output scrolls while it is above or below the terminal.
    fn drag_selection(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.selecting {
            return;
        }
        let Some(bounds) = self.bounds.get() else {
            return;
        };
        if position.y < bounds.top() {
            self.tell(TerminalAction::Scroll(1), cx);
        } else if position.y > bounds.bottom() {
            self.tell(TerminalAction::Scroll(-1), cx);
        }
        if let Some(cell) = self.cell_at(position) {
            self.tell(TerminalAction::ExtendSelection(cell), cx);
        }
        cx.notify();
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (default_fg, default_bg) = (theme.foreground, theme.background);
        let selection_bg = theme.selection;
        let font = gpui_kit::font(theme.mono_font_family.clone());
        let font_id = window.text_system().resolve_font(&font);
        self.cell_width = window.text_system().advance(font_id, theme::MONO_FONT_SIZE, 'm').map(|s| s.width).unwrap_or(px(8.));

        // Fit the grid to the space measured on the previous frame.
        if let Some(bounds) = self.bounds.get() {
            let columns = (f32::from(bounds.size.width) / f32::from(self.cell_width)).floor().max(2.) as usize;
            let lines = (f32::from(bounds.size.height) / LINE_HEIGHT).floor().max(1.) as usize;
            if columns != self.fit.columns || lines != self.fit.lines {
                self.resize(TerminalSize { columns, lines, cell_width: f32::from(self.cell_width) as u16, cell_height: LINE_HEIGHT as u16 }, cx);
            }
        }

        self.grid = self.current_grid().unwrap_or(self.fit);
        let fit_here = self.sized_elsewhere().then(|| {
            let tooltip = format!("Another window sized this terminal ({} × {}); fit it to this one", self.grid.columns, self.grid.lines);
            div().absolute().top_1().right_3().child(
                Button::new("fit-terminal").label("Fit to This Window").small().tooltip(tooltip).on_click(cx.listener(|this, _, _, cx| this.fit_here(cx))),
            )
        });
        let focused = self.focus.is_focused(window);
        let screen = self.screen();
        self.mode = TermMode::from_bits_truncate(screen.mode);
        self.has_selection = screen.lines.iter().flat_map(|line| &line.runs).any(|run| run.style.selected);
        self.scroll.update(screen.lines.len(), screen.history, screen.scrolled_back);
        let (rows, blocks): (Vec<_>, Vec<_>) = screen
            .lines
            .into_iter()
            .map(|line| {
                let mut runs: Vec<TextRun> = line
                    .runs
                    .iter()
                    .map(|run| {
                        let mut fg = to_hsla(run.fg, default_fg, default_bg);
                        let mut bg = to_hsla(run.bg, default_fg, default_bg);
                        if run.style.dim {
                            fg = fg.opacity(0.7);
                        }
                        if run.style.selected {
                            bg = selection_bg;
                        }
                        if run.style.cursor && focused {
                            fg = default_bg;
                            bg = default_fg;
                        }
                        let mut run_font = font.clone();
                        if run.style.bold {
                            run_font.weight = FontWeight::BOLD;
                        }
                        if run.style.italic {
                            run_font.style = FontStyle::Italic;
                        }
                        let background = (bg != default_bg).then_some(bg);
                        let underline = (run.style.underline || (run.style.cursor && !focused))
                            .then(|| UnderlineStyle { thickness: px(1.), color: Some(fg), wavy: false });
                        TextRun { len: run.len, font: run_font, color: fg, background_color: background, underline, strikethrough: None }
                    })
                    .collect();
                let (text, blocks) = blocks::take_blocks(line.text, &mut runs);
                ((text, runs), blocks)
            })
            .unzip();

        let grid_bounds = self.bounds.clone();
        let cell_width = f32::from(self.cell_width);
        let bounds = self.bounds.clone();
        let view = cx.entity().downgrade();
        let grid = div()
            .relative()
            .size_full()
            .overflow_hidden()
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
                        .text_size(theme::MONO_FONT_SIZE)
                        .line_height(px(LINE_HEIGHT))
                        .whitespace_nowrap()
                        .child(StyledText::new(text).with_runs(runs))
                        .into_any_element()
                };
                element
            }))
            .child(
                canvas(|_, _, _| {}, move |_, _, window, _| {
                    if let Some(bounds) = grid_bounds.get() {
                        blocks::paint(&blocks, bounds, cell_width, LINE_HEIGHT, window);
                    }
                })
                .absolute()
                .size_full(),
            );
        div()
            .id("terminal")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(default_bg)
            .px_3()
            .py_2()
            .on_key_down(cx.listener(Self::on_key_down))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .child(grid)
            .child(Scrollbar::vertical(&self.scroll))
            .children(fit_here)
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
