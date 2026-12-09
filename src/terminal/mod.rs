//! An embedded terminal: alacritty_terminal does the emulation and the PTY
//! (ConPTY on Windows), this view draws the grid with GPUI and sends keys back.

mod colors;
mod input;
mod keys;
mod mouse;

use std::borrow::Cow;
use std::cell::Cell as StdCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use alacritty_terminal::event::{Event as TermEvent, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, Msg, Notifier};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Processor};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;
use smol::channel::Sender;

use colors::{palette, to_hsla};
use keys::key_to_bytes;

const FONT_SIZE: f32 = 13.;
const LINE_HEIGHT: f32 = 18.;

/// What a terminal is running; build and run terminals are managed by F5.
#[derive(Clone, Debug, PartialEq)]
pub enum TerminalKind {
    Shell,
    Build,
    Run(String),
}

/// How a terminal's process ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    Code(i32),
    /// Killed by us, or gone without reporting a code.
    Killed,
}

impl Exit {
    fn from_code(code: Option<i32>) -> Self {
        match code {
            Some(code) => Exit::Code(code),
            None => Exit::Killed,
        }
    }

    pub fn code(self) -> Option<i32> {
        match self {
            Exit::Code(code) => Some(code),
            Exit::Killed => None,
        }
    }

    pub fn succeeded(self) -> bool {
        self == Exit::Code(0)
    }
}

pub enum TerminalEvent {
    Exited(Exit),
}

#[derive(Clone)]
struct Listener(Sender<TermEvent>);

impl EventListener for Listener {
    fn send_event(&self, event: TermEvent) {
        let _ = self.0.send_blocking(event);
    }
}

#[derive(Clone, Copy)]
struct Size {
    columns: usize,
    lines: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.lines
    }
    fn screen_lines(&self) -> usize {
        self.lines
    }
    fn columns(&self) -> usize {
        self.columns
    }
}

/// Where a terminal's text comes from.
enum Source {
    /// A process in a pseudo-terminal, which gets the keys typed.
    Pty {
        notifier: Notifier,
        /// The process id until it has exited.
        pid: Option<u32>,
    },
    /// Text handed to [`TerminalView::feed`]: the output of a program under the
    /// debugger, which has no input.
    Output(Processor),
}

pub struct TerminalView {
    pub kind: TerminalKind,
    pub title: SharedString,
    term: Arc<FairMutex<Term<Listener>>>,
    source: Source,
    initial_cwd: Option<PathBuf>,
    /// `None` while the process runs.
    exit: Option<Exit>,
    focus: FocusHandle,
    size: Size,
    bounds: Rc<StdCell<Option<Bounds<Pixels>>>>,
    cell_width: Pixels,
    scroll_remainder: f32,
    on_double_click: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
}

impl EventEmitter<TerminalEvent> for TerminalView {}

/// A started terminal process, not yet attached to a view.
pub struct TerminalParts {
    kind: TerminalKind,
    title: SharedString,
    term: Arc<FairMutex<Term<Listener>>>,
    notifier: Notifier,
    pid: Option<u32>,
    size: Size,
    events: smol::channel::Receiver<TermEvent>,
    cwd: PathBuf,
}

impl TerminalView {
    /// Start `program args` (or the default shell when `None`) in `cwd`.
    pub fn spawn(
        kind: TerminalKind,
        title: impl Into<SharedString>,
        command: Option<(String, Vec<String>)>,
        cwd: PathBuf,
    ) -> anyhow::Result<TerminalParts> {
        static ENV: std::sync::Once = std::sync::Once::new();
        ENV.call_once(tty::setup_env);

        let size = Size { columns: 120, lines: 24 };
        let (program, args) = command.unwrap_or_else(default_shell);
        let mut env = HashMap::new();
        env.insert("DOTNET_CLI_TELEMETRY_OPTOUT".to_string(), "1".to_string());
        let options = tty::Options {
            shell: Some(tty::Shell::new(program, args)),
            working_directory: Some(cwd.clone()),
            drain_on_exit: true,
            env,
            #[cfg(windows)]
            escape_args: true,
        };
        let pty = tty::new(&options, window_size(size, px(8.)), 0)?;
        #[cfg(windows)]
        let pid = pty.child_watcher().pid().map(|p| p.get());
        #[cfg(not(windows))]
        let pid = Some(pty.child().id());

        let (tx, events) = smol::channel::unbounded::<TermEvent>();
        let config = Config { scrolling_history: 20_000, ..Config::default() };
        let term = Arc::new(FairMutex::new(Term::new(config, &size, Listener(tx.clone()))));
        let event_loop = EventLoop::new(term.clone(), Listener(tx), pty, true, false)?;
        let notifier = Notifier(event_loop.channel());
        event_loop.spawn();
        Ok(TerminalParts { kind, title: title.into(), term, notifier, pid, size, events, cwd })
    }

    pub fn from_parts(parts: TerminalParts, cx: &mut Context<Self>) -> Self {
        let rx = parts.events;
        cx.spawn(async move |this, cx| {
            while let Ok(first) = rx.recv().await {
                let mut events = vec![first];
                while let Ok(more) = rx.try_recv() {
                    events.push(more);
                }
                if this.update(cx, |this, cx| events.into_iter().for_each(|e| this.on_term_event(e, cx))).is_err() {
                    break;
                }
            }
        })
        .detach();

        Self {
            kind: parts.kind,
            title: parts.title,
            term: parts.term,
            source: Source::Pty { notifier: parts.notifier, pid: parts.pid },
            initial_cwd: Some(parts.cwd),
            exit: None,
            focus: cx.focus_handle(),
            size: parts.size,
            bounds: Rc::new(StdCell::new(None)),
            cell_width: px(8.),
            scroll_remainder: 0.,
            on_double_click: None,
        }
    }

    /// A terminal showing the text given to [`Self::feed`] until [`Self::finish`].
    pub fn output(kind: TerminalKind, title: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        let size = Size { columns: 120, lines: 24 };
        let config = Config { scrolling_history: 20_000, ..Config::default() };
        // Nothing answers the terminal's requests (there is no process to answer).
        let (tx, _) = smol::channel::unbounded::<TermEvent>();
        Self {
            kind,
            title: title.into(),
            term: Arc::new(FairMutex::new(Term::new(config, &size, Listener(tx)))),
            source: Source::Output(Processor::new()),
            initial_cwd: None,
            exit: None,
            focus: cx.focus_handle(),
            size,
            bounds: Rc::new(StdCell::new(None)),
            cell_width: px(8.),
            scroll_remainder: 0.,
            on_double_click: None,
        }
    }

    /// Show `text` as a program's output. Lines end in `\n` alone: no terminal
    /// driver adds the carriage return a pseudo-terminal would.
    pub fn feed(&mut self, text: &str, cx: &mut Context<Self>) {
        let Source::Output(parser) = &mut self.source else { return };
        let text = text.replace('\n', "\r\n");
        parser.advance(&mut *self.term.lock(), text.as_bytes());
        cx.notify();
    }

    /// The program whose output this shows has ended.
    pub fn finish(&mut self, exit: Exit, cx: &mut Context<Self>) {
        self.on_exit(exit, cx);
        cx.notify();
    }

    pub fn on_double_click(&mut self, f: impl Fn(String, &mut Window, &mut App) + 'static) {
        self.on_double_click = Some(Rc::new(f));
    }

    pub fn is_running(&self) -> bool {
        self.exit.is_none()
    }

    pub fn accepts_input(&self) -> bool {
        self.is_running() && matches!(self.source, Source::Pty { .. })
    }

    pub fn initial_cwd(&self) -> Option<&Path> {
        self.initial_cwd.as_deref()
    }

    /// Queue bytes for the existing process; output-only debugger tabs cannot receive input.
    fn send_bytes(&self, bytes: Vec<u8>) -> anyhow::Result<usize> {
        let length = input::send(&self.source, self.exit, bytes)?;
        self.term.lock().scroll_display(Scroll::Bottom);
        Ok(length)
    }

    pub fn execute_command(&self, command: &str) -> anyhow::Result<usize> {
        anyhow::ensure!(!command.trim().is_empty(), "The command cannot be empty");
        self.send_bytes(input::command_bytes(command))
    }

    /// Raw text, including control characters, without paste processing or implicit line endings.
    pub fn send_input(&self, text: &str, press_enter: bool) -> anyhow::Result<usize> {
        let mut bytes = text.as_bytes().to_vec();
        if press_enter {
            bytes.push(b'\r');
        }
        anyhow::ensure!(!bytes.is_empty(), "Give input text or press_enter=true");
        self.send_bytes(bytes)
    }

    /// How the process ended; `None` while it runs.
    pub fn exit(&self) -> Option<Exit> {
        self.exit
    }

    /// Kill the process and everything it started.
    pub fn kill(&mut self) {
        if let Source::Pty { notifier, pid } = &mut self.source {
            if let Some(pid) = pid.take() {
                crate::process::kill_tree(pid);
            }
            let _ = notifier.0.send(Msg::Shutdown);
        }
        if self.exit.is_none() {
            self.exit = Some(Exit::Killed);
        }
    }

    /// Every line of output (scrollback included), joining soft-wrapped rows.
    pub fn text_lines(&self) -> Vec<String> {
        let term = self.term.lock();
        let grid = term.grid();
        let mut lines = Vec::new();
        let mut current = String::new();
        for line in grid.topmost_line().0..=grid.bottommost_line().0 {
            let row = &grid[Line(line)];
            let columns = grid.columns();
            for col in 0..columns {
                let cell = &row[Column(col)];
                if !cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    current.push(cell.c);
                }
            }
            if !row[Column(columns - 1)].flags.contains(Flags::WRAPLINE) {
                lines.push(current.trim_end().to_string());
                current.clear();
            }
        }
        if !current.is_empty() {
            lines.push(current.trim_end().to_string());
        }
        lines
    }

    fn on_term_event(&mut self, event: TermEvent, cx: &mut Context<Self>) {
        match event {
            TermEvent::PtyWrite(text) => self.write(text.into_bytes()),
            TermEvent::ChildExit(status) => self.on_exit(Exit::from_code(status.code()), cx),
            TermEvent::Exit => self.on_exit(Exit::Killed, cx),
            TermEvent::ClipboardStore(_, text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            TermEvent::ClipboardLoad(_, format) => {
                let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
                self.write(format(&text).into_bytes());
            }
            TermEvent::ColorRequest(index, format) => {
                let rgb = self.term.lock().colors()[index].unwrap_or_else(|| palette(index));
                self.write(format(rgb).into_bytes());
            }
            TermEvent::TextAreaSizeRequest(format) => {
                let text = format(window_size(self.size, self.cell_width));
                self.write(text.into_bytes());
            }
            _ => {}
        }
        cx.notify();
    }

    /// The process is gone. Its id may be given to another process from now on, so
    /// forget it: a later [`Self::kill`] must not reach whatever runs under it then.
    fn on_exit(&mut self, exit: Exit, cx: &mut Context<Self>) {
        if let Source::Pty { pid, .. } = &mut self.source {
            *pid = None;
        }
        if self.exit.is_none() {
            self.exit = Some(exit);
            cx.emit(TerminalEvent::Exited(exit));
        }
    }

    fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        if let Source::Pty { notifier, .. } = &self.source {
            if !bytes.is_empty() {
                let _ = notifier.0.send(Msg::Input(bytes));
            }
        }
    }

    fn resize(&mut self, size: Size) {
        self.size = size;
        self.term.lock().resize(size);
        if let Source::Pty { notifier, .. } = &self.source {
            let _ = notifier.0.send(Msg::Resize(window_size(size, self.cell_width)));
        }
    }

    fn paste(&self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else { return };
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        if self.term.lock().mode().contains(TermMode::BRACKETED_PASTE) {
            self.write(format!("\x1b[200~{text}\x1b[201~").into_bytes());
        } else {
            self.write(text.into_bytes());
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let m = &keystroke.modifiers;
        if (m.control || m.platform) && keystroke.key == "v" {
            self.paste(cx);
            cx.stop_propagation();
            return;
        }
        let app_cursor = self.term.lock().mode().contains(TermMode::APP_CURSOR);
        if let Some(bytes) = key_to_bytes(keystroke, app_cursor) {
            self.term.lock().scroll_display(Scroll::Bottom);
            self.write(bytes);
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
            let mode = *self.term.lock().mode();
            let bounds = self.bounds.get();
            let (column, row) = bounds.map_or((0, 0), |bounds| {
                let column = (f32::from(event.position.x - bounds.origin.x) / f32::from(self.cell_width)).floor().max(0.) as usize;
                let row = (f32::from(event.position.y - bounds.origin.y) / LINE_HEIGHT).floor().max(0.) as usize;
                (column.min(self.size.columns - 1), row.min(self.size.lines - 1))
            });
            if let Some(bytes) = mouse::wheel_bytes(mode, event.modifiers, column, row, lines) {
                self.write(bytes);
            } else {
                self.term.lock().scroll_display(Scroll::Delta(lines));
            }
            cx.notify();
        }
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        if event.click_count < 2 {
            return;
        }
        let (Some(bounds), Some(callback)) = (self.bounds.get(), self.on_double_click.clone()) else { return };
        let row = (f32::from(event.position.y - bounds.origin.y) / LINE_HEIGHT).floor() as i32;
        let text = {
            let term = self.term.lock();
            let grid = term.grid();
            let line = Line(row - grid.display_offset() as i32);
            if line < grid.topmost_line() || line > grid.bottommost_line() {
                return;
            }
            let row = &grid[line];
            (0..grid.columns()).map(|c| row[Column(c)].c).collect::<String>()
        };
        callback(text.trim().to_string(), window, cx);
    }
}

fn default_shell() -> (String, Vec<String>) {
    if cfg!(windows) {
        let has_pwsh = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).any(|d| d.join("pwsh.exe").exists()))
            .unwrap_or(false);
        let program = if has_pwsh { "pwsh.exe" } else { "powershell.exe" };
        (program.to_string(), vec!["-NoLogo".to_string()])
    } else {
        (std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".to_string()), Vec::new())
    }
}

fn window_size(size: Size, cell_width: Pixels) -> WindowSize {
    WindowSize {
        num_lines: size.lines as u16,
        num_cols: size.columns as u16,
        cell_width: f32::from(cell_width) as u16,
        cell_height: LINE_HEIGHT as u16,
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
                self.resize(Size { columns, lines });
            }
        }

        let focused = self.focus.is_focused(window);
        let mut rows: Vec<(String, Vec<TextRun>)> = vec![(String::new(), Vec::new()); self.size.lines];
        {
            let term = self.term.lock();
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
                canvas(move |b, _, _| bounds.set(Some(b)), |_, _, _, _| {})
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

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Drop for TerminalView {
    fn drop(&mut self) {
        self.kill();
    }
}
