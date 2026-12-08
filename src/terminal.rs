//! An embedded terminal: alacritty_terminal does the emulation and the PTY
//! (ConPTY on Windows), this view draws the grid with GPUI and sends keys back.

use std::borrow::Cow;
use std::cell::Cell as StdCell;
use std::collections::HashMap;
use std::path::PathBuf;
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
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Rgb};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;
use smol::channel::Sender;

const FONT_SIZE: f32 = 13.;
const LINE_HEIGHT: f32 = 18.;

/// What a terminal is running; build and run terminals are managed by F5.
#[derive(Clone, Debug, PartialEq)]
pub enum TerminalKind {
    Shell,
    Build,
    Run(String),
}

pub enum TerminalEvent {
    Exited(Option<i32>),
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

pub struct TerminalView {
    pub kind: TerminalKind,
    pub title: SharedString,
    term: Arc<FairMutex<Term<Listener>>>,
    notifier: Notifier,
    pid: Option<u32>,
    exit: Option<Option<i32>>,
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
            working_directory: Some(cwd),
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
        Ok(TerminalParts { kind, title: title.into(), term, notifier, pid, size, events })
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
            notifier: parts.notifier,
            pid: parts.pid,
            exit: None,
            focus: cx.focus_handle(),
            size: parts.size,
            bounds: Rc::new(StdCell::new(None)),
            cell_width: px(8.),
            scroll_remainder: 0.,
            on_double_click: None,
        }
    }

    pub fn on_double_click(&mut self, f: impl Fn(String, &mut Window, &mut App) + 'static) {
        self.on_double_click = Some(Rc::new(f));
    }

    pub fn is_running(&self) -> bool {
        self.exit.is_none()
    }

    pub fn exit_code(&self) -> Option<Option<i32>> {
        self.exit
    }

    /// Kill the process and everything it started.
    pub fn kill(&mut self) {
        if let Some(pid) = self.pid.take() {
            crate::runner::kill_tree(pid);
        }
        if self.exit.is_none() {
            self.exit = Some(None);
        }
        let _ = self.notifier.0.send(Msg::Shutdown);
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
            TermEvent::ChildExit(status) => {
                if self.exit.is_none() {
                    self.exit = Some(status.code());
                    cx.emit(TerminalEvent::Exited(status.code()));
                }
            }
            TermEvent::Exit => {
                if self.exit.is_none() {
                    self.exit = Some(None);
                    cx.emit(TerminalEvent::Exited(None));
                }
            }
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

    fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        if !bytes.is_empty() {
            let _ = self.notifier.0.send(Msg::Input(bytes));
        }
    }

    fn resize(&mut self, size: Size) {
        self.size = size;
        self.term.lock().resize(size);
        let _ = self.notifier.0.send(Msg::Resize(window_size(size, self.cell_width)));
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
        let delta = event.delta.pixel_delta(px(LINE_HEIGHT));
        self.scroll_remainder += f32::from(delta.y) / LINE_HEIGHT;
        let lines = self.scroll_remainder.trunc() as i32;
        if lines != 0 {
            self.scroll_remainder -= lines as f32;
            self.term.lock().scroll_display(Scroll::Delta(lines));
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

fn key_to_bytes(keystroke: &Keystroke, app_cursor: bool) -> Option<Vec<u8>> {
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

/// Visual Studio's "Campbell"-like palette.
fn palette(index: usize) -> Rgb {
    const BASE: [u32; 16] = [
        0x0c0c0c, 0xc50f1f, 0x13a10e, 0xc19c00, 0x3b78ff, 0x881798, 0x3a96dd, 0xcccccc, 0x767676, 0xe74856, 0x16c60c, 0xf9f1a5,
        0x3b78ff, 0xb4009e, 0x61d6d6, 0xf2f2f2,
    ];
    let rgb = |v: u32| Rgb { r: (v >> 16) as u8, g: (v >> 8) as u8, b: v as u8 };
    match index {
        0..16 => rgb(BASE[index]),
        16..232 => {
            let i = index - 16;
            let level = |n: usize| if n == 0 { 0 } else { (55 + n * 40) as u8 };
            Rgb { r: level(i / 36), g: level((i / 6) % 6), b: level(i % 6) }
        }
        232..256 => {
            let v = (8 + (index - 232) * 10) as u8;
            Rgb { r: v, g: v, b: v }
        }
        _ => rgb(0xcccccc),
    }
}

fn to_hsla(rgb: Rgb) -> Hsla {
    gpui_kit::rgb(((rgb.r as u32) << 16) | ((rgb.g as u32) << 8) | rgb.b as u32).into()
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
