//! An embedded terminal: alacritty_terminal does the emulation and the PTY
//! (ConPTY on Windows). Frontends draw its screen ([`Terminal::screen`]) and send it
//! input; the workspace that owns it hands it the PTY's events.

mod input;
mod palette;
mod screen;
mod selection;

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use alacritty_terminal::event::{Event as TermEvent, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, Msg, Notifier};
use alacritty_terminal::grid::{Dimensions, Grid, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::Processor;
use serde::{Deserialize, Serialize};
use smol::channel::{Receiver, Sender};

use crate::events::{ClipboardFormat, TerminalId};
use crate::plugin::CommandLine;
use palette::palette;
pub use screen::{CellStyle, ScreenColor, ScreenLine, ScreenRun, TerminalScreen};
pub use selection::{ScreenCell, SelectionUnit};

/// The emulated screen and scrollback.
type TerminalGrid = Arc<FairMutex<Term<Listener>>>;

/// What a terminal is running; build and run terminals are managed by F5.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum TerminalKind {
    Shell,
    Build,
    Run(String),
    /// The output of a test run.
    Tests,
}

impl TerminalKind {
    /// Whether F5 starts it: a build or an app.
    pub fn is_of_run(&self) -> bool {
        matches!(self, TerminalKind::Build | TerminalKind::Run(_))
    }
}

/// How a terminal's process ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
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

/// What a terminal's event asks of its owner.
pub(crate) enum Notice {
    /// The process ended.
    Exited(Exit),
    /// The program put this text on the clipboard.
    Copy(String),
    /// The program asks for the clipboard's text, in this format.
    Paste(ClipboardFormat),
}

/// Hands the emulator's events to the terminal's owner.
#[derive(Clone)]
struct Listener(Sender<TermEvent>);

impl EventListener for Listener {
    fn send_event(&self, event: TermEvent) {
        let _ = self.0.send_blocking(event);
    }
}

/// The size of a terminal's grid, and of one of its cells in pixels (programs may ask).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalSize {
    pub columns: usize,
    pub lines: usize,
    pub cell_width: u16,
    pub cell_height: u16,
}

impl Default for TerminalSize {
    fn default() -> Self {
        Self { columns: 120, lines: 24, cell_width: 8, cell_height: 18 }
    }
}

impl TerminalSize {
    fn window_size(self) -> WindowSize {
        WindowSize { num_lines: self.lines as u16, num_cols: self.columns as u16, cell_width: self.cell_width, cell_height: self.cell_height }
    }
}

impl Dimensions for TerminalSize {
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
    /// Text handed to [`Terminal::feed`]: the output of a program under the
    /// debugger, which has no input.
    Output(Box<Processor>),
}

pub struct Terminal {
    id: TerminalId,
    pub kind: TerminalKind,
    pub title: String,
    term: TerminalGrid,
    source: Source,
    initial_cwd: Option<PathBuf>,
    /// `None` while the process runs.
    exit: Option<Exit>,
    size: TerminalSize,
}

impl Terminal {
    /// Start `program args` (or the default shell when `None`) in `cwd`. The
    /// receiver yields the PTY's events, for [`Self::on_event`].
    /// `env` is added to the IDE's own environment.
    pub(crate) fn spawn(
        kind: TerminalKind,
        title: &str,
        command: Option<CommandLine>,
        cwd: PathBuf,
        env: &[(&str, &str)],
    ) -> anyhow::Result<(Self, Receiver<TermEvent>)> {
        static ENV: std::sync::Once = std::sync::Once::new();
        ENV.call_once(setup_env);

        let size = TerminalSize::default();
        let CommandLine { program, args } = command.unwrap_or_else(default_shell);
        let env: HashMap<String, String> = env.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect();
        let options = tty::Options {
            shell: Some(tty::Shell::new(program, args)),
            working_directory: Some(cwd.clone()),
            drain_on_exit: true,
            env,
            #[cfg(windows)]
            escape_args: true,
        };
        let pty = tty::new(&options, size.window_size(), 0)?;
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
        let terminal = Self {
            id: TerminalId::next(),
            kind,
            title: title.to_string(),
            term,
            source: Source::Pty { notifier, pid },
            initial_cwd: Some(cwd),
            exit: None,
            size,
        };
        Ok((terminal, events))
    }

    /// A terminal showing the text given to [`Self::feed`] until [`Self::finish`].
    pub(crate) fn output(kind: TerminalKind, title: &str) -> Self {
        let size = TerminalSize::default();
        let config = Config { scrolling_history: 20_000, ..Config::default() };
        // Nothing answers the terminal's requests (there is no process to answer).
        let (tx, _) = smol::channel::unbounded::<TermEvent>();
        Self {
            id: TerminalId::next(),
            kind,
            title: title.to_string(),
            term: Arc::new(FairMutex::new(Term::new(config, &size, Listener(tx)))),
            source: Source::Output(Box::new(Processor::new())),
            initial_cwd: None,
            exit: None,
            size,
        }
    }

    pub fn id(&self) -> TerminalId {
        self.id
    }

    pub fn size(&self) -> TerminalSize {
        self.size
    }

    /// Show `text` as a program's output. Lines end in `\n` alone: no terminal
    /// driver adds the carriage return a pseudo-terminal would.
    pub(crate) fn feed(&mut self, text: &str) {
        let Source::Output(parser) = &mut self.source else {
            return;
        };
        let text = text.replace('\n', "\r\n");
        parser.advance(&mut *self.term.lock(), text.as_bytes());
    }

    /// The program whose output this shows has ended. Returns whether this ended it.
    pub(crate) fn finish(&mut self, exit: Exit) -> bool {
        self.on_exit(exit)
    }

    pub fn is_running(&self) -> bool {
        self.exit.is_none()
    }

    /// The process it shows, while it runs; none for the output of a program.
    pub(crate) fn process(&self) -> Option<u32> {
        match &self.source {
            Source::Pty { pid, .. } => *pid,
            Source::Output(_) => None,
        }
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

    /// Bytes for the process as typed: the view follows the input to the bottom,
    /// and the selection goes.
    pub fn type_bytes(&self, bytes: Vec<u8>) {
        let mut term = self.term.lock();
        term.selection = None;
        term.scroll_display(Scroll::Bottom);
        drop(term);
        self.write(bytes);
    }

    /// Save `bytes`, an image whose file extension is `extension`, where the program can
    /// read it, and paste the file's path: Codex and Claude Code take a pasted image path
    /// as the image. Returns where the image was saved.
    pub fn paste_image(&self, bytes: &[u8], extension: &str) -> anyhow::Result<PathBuf> {
        anyhow::ensure!(!extension.is_empty() && extension.chars().all(|c| c.is_ascii_alphanumeric()), "`{extension}` is not an image file extension");
        let dir = std::env::temp_dir().join("code-code-pasted-images");
        std::fs::create_dir_all(&dir)?;
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
        let path = dir.join(format!("image-{stamp}.{extension}"));
        std::fs::write(&path, bytes)?;
        self.paste(&path.to_string_lossy());
        Ok(path)
    }

    /// Paste `text`, bracketed when the program asked for that; the selection goes.
    pub fn paste(&self, text: &str) {
        let text = input::carriage_returns(text);
        let mut term = self.term.lock();
        term.selection = None;
        let bracketed = term.mode().contains(TermMode::BRACKETED_PASTE);
        drop(term);
        if bracketed {
            self.write(format!("\x1b[200~{text}\x1b[201~").into_bytes());
        } else {
            self.write(text.into_bytes());
        }
    }

    /// Move the view `lines` up (positive) or down through the scrollback.
    pub fn scroll(&self, lines: i32) {
        self.term.lock().scroll_display(Scroll::Delta(lines));
    }

    /// How the process ended; `None` while it runs.
    pub fn exit(&self) -> Option<Exit> {
        self.exit
    }

    /// Kill the process and everything it started.
    pub(crate) fn kill(&mut self) {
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
        logical_lines(grid)
            .into_iter()
            .map(|rows| {
                let mut text = String::new();
                for line in rows.start().0..=rows.end().0 {
                    let row = &grid[Line(line)];
                    for col in 0..grid.columns() {
                        let cell = &row[Column(col)];
                        if !cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                            text.push(cell.c);
                        }
                    }
                }
                text.trim_end().to_string()
            })
            .collect()
    }

    /// The text of the screen's row `row` (zero-based, as shown), trimmed.
    pub fn screen_line(&self, row: i32) -> Option<String> {
        let term = self.term.lock();
        let grid = term.grid();
        let line = Line(row - grid.display_offset() as i32);
        if line < grid.topmost_line() || line > grid.bottommost_line() {
            return None;
        }
        let row = &grid[line];
        Some((0..grid.columns()).map(|c| row[Column(c)].c).collect::<String>().trim().to_string())
    }

    /// Handle an event of the PTY; returns what the owner has to act on.
    pub(crate) fn on_event(&mut self, event: TermEvent) -> Option<Notice> {
        match event {
            TermEvent::PtyWrite(text) => self.write(text.into_bytes()),
            TermEvent::ChildExit(status) => {
                let exit = Exit::from_code(status.code());
                return self.on_exit(exit).then_some(Notice::Exited(exit));
            }
            TermEvent::Exit => return self.on_exit(Exit::Killed).then_some(Notice::Exited(Exit::Killed)),
            TermEvent::ClipboardStore(_, text) => return Some(Notice::Copy(text)),
            TermEvent::ClipboardLoad(_, format) => return Some(Notice::Paste(format)),
            TermEvent::ColorRequest(index, format) => {
                let rgb = self.term.lock().colors()[index].unwrap_or_else(|| palette(index));
                self.write(format(rgb).into_bytes());
            }
            TermEvent::TextAreaSizeRequest(format) => {
                let text = format(self.size.window_size());
                self.write(text.into_bytes());
            }
            _ => {}
        }
        None
    }

    /// The process is gone. Its id may be given to another process from now on, so
    /// forget it: a later [`Self::kill`] must not reach whatever runs under it then.
    /// Returns whether this is the first word of its end.
    fn on_exit(&mut self, exit: Exit) -> bool {
        if let Source::Pty { pid, .. } = &mut self.source {
            *pid = None;
        }
        if self.exit.is_some() {
            return false;
        }
        self.exit = Some(exit);
        true
    }

    /// Bytes for the process, as they are: keys, replies to its requests, pastes.
    pub fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        if let Source::Pty { notifier, .. } = &self.source && !bytes.is_empty() {
            let _ = notifier.0.send(Msg::Input(bytes));
        }
    }

    /// Fit the grid to the space a frontend gives it.
    pub fn resize(&mut self, size: TerminalSize) {
        if size == self.size {
            return;
        }
        self.size = size;
        self.term.lock().resize(size);
        if let Source::Pty { notifier, .. } = &self.source {
            let _ = notifier.0.send(Msg::Resize(size.window_size()));
        }
    }
}

/// The rows of each line of output, scrollback included: a line wrapped onto
/// several rows is one line.
fn logical_lines(grid: &Grid<Cell>) -> Vec<RangeInclusive<Line>> {
    let last_column = Column(grid.columns() - 1);
    let mut lines = Vec::new();
    let mut start = grid.topmost_line();
    for line in grid.topmost_line().0..=grid.bottommost_line().0 {
        if !grid[Line(line)][last_column].flags.contains(Flags::WRAPLINE) {
            lines.push(start..=Line(line));
            start = Line(line + 1);
        }
    }
    if start <= grid.bottommost_line() {
        lines.push(start..=grid.bottommost_line());
    }
    lines
}

/// Set up the environment the terminals' processes inherit: the terminal they run
/// in shows colors, so a `NO_COLOR` the IDE inherited (from an agent's shell that
/// started it, say) must not turn them off.
fn setup_env() {
    tty::setup_env();
    // SAFETY: done once, like `tty::setup_env`'s own changes, before any terminal starts.
    unsafe { std::env::remove_var("NO_COLOR") };
}

fn default_shell() -> CommandLine {
    if cfg!(windows) {
        let has_pwsh = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).any(|d| d.join("pwsh.exe").exists()))
            .unwrap_or(false);
        let program = if has_pwsh {
            "pwsh.exe"
        } else {
            "powershell.exe"
        };
        CommandLine { program: program.to_string(), args: vec!["-NoLogo".to_string()] }
    } else {
        CommandLine { program: std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".to_string()), args: Vec::new() }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.kill();
    }
}
