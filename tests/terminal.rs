//! code-code in a terminal, as a shell runs it: on Windows that is code-code.com, which is
//! the `code-code-console` tried here, and runs the windowed code-code.exe in its console.

mod home;

use std::collections::HashMap;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event, EventListener, Notify as _, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, Notifier};
use alacritty_terminal::grid::Dimensions as _;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::tty;
use code_code_core::terminal::TerminalSize;

use home::{Home, environment, free_port};

/// How long code-code may take to start or to answer.
const PATIENCE: Duration = Duration::from_secs(60);

/// How long to wait before looking at a terminal again.
const PAUSE: Duration = Duration::from_millis(20);

/// What a shell runs for `code-code`.
const CODE_CODE: &str = env!("CARGO_BIN_EXE_code-code-console");

/// The home of a code-code that serves projects, for one test at a time. On Windows such a
/// code-code has the settings of the user running the test, so there is none but on a build
/// server. No chat host starts in it, as one would go on after the test: a file is where it
/// would have its folder.
fn serving_home() -> Option<(Home, MutexGuard<'static, ()>)> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    if cfg!(windows) && std::env::var_os("CI").is_none() {
        return None;
    }
    let turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let home = Home::new(free_port(), serde_json::json!([]));
    std::fs::write(home.root.join("chat"), "").unwrap();
    Some((home, turn))
}

#[derive(Clone)]
struct Listener(Sender<Event>);

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let _ = self.0.send(event);
    }
}

/// A terminal with code-code in it.
struct Terminal {
    screen: Arc<FairMutex<Term<Listener>>>,
    keyboard: Notifier,
    events: Receiver<Event>,
    ended: Option<ExitStatus>,
}

impl Terminal {
    /// A terminal running `code-code args` with the variables `environment`.
    fn run(args: &[&str], environment: HashMap<String, String>) -> Self {
        let size = TerminalSize { columns: 160, lines: 40, ..TerminalSize::default() };
        let options = tty::Options {
            shell: Some(tty::Shell::new(CODE_CODE.into(), args.iter().map(|arg| arg.to_string()).collect())),
            drain_on_exit: true,
            env: environment,
            #[cfg(windows)]
            escape_args: true,
            ..tty::Options::default()
        };
        let window = WindowSize { num_lines: size.lines as u16, num_cols: size.columns as u16, cell_width: size.cell_width, cell_height: size.cell_height };
        let pty = tty::new(&options, window, 0).unwrap();
        let (sender, events) = channel();
        let screen = Arc::new(FairMutex::new(Term::new(Config::default(), &size, Listener(sender.clone()))));
        let events_of_pty = EventLoop::new(screen.clone(), Listener(sender), pty, true, false).unwrap();
        let keyboard = Notifier(events_of_pty.channel());
        events_of_pty.spawn();
        Self { screen, keyboard, events, ended: None }
    }

    fn press(&self, keys: &'static [u8]) {
        self.keyboard.notify(keys);
    }

    /// Answer what the program asked the terminal, and notice its end.
    fn follow(&mut self) {
        for event in self.events.try_iter() {
            match event {
                Event::PtyWrite(answer) => self.keyboard.notify(answer.into_bytes()),
                Event::ChildExit(status) => self.ended = Some(status),
                _ => {}
            }
        }
    }

    /// What the terminal shows.
    fn text(&self) -> String {
        let screen = self.screen.lock();
        let rows = screen.grid().display_iter().map(|cell| cell.c).collect::<Vec<_>>();
        rows.chunks(screen.columns()).map(|row| row.iter().collect::<String>().trim_end().to_owned() + "\n").collect()
    }

    /// Wait until the terminal shows `text`.
    fn wait_for(&mut self, text: &str) {
        self.wait_for_any(&[text]);
    }

    /// Wait until the terminal shows one of `texts`.
    fn wait_for_any(&mut self, texts: &[&str]) {
        let started = Instant::now();
        while !texts.iter().any(|text| self.text().contains(text)) {
            assert!(started.elapsed() < PATIENCE, "the terminal never showed any of {texts:?}:\n{}", self.text());
            self.follow();
            std::thread::sleep(PAUSE);
        }
    }

    /// Wait until the program ended, and return its code.
    fn wait_for_end(&mut self) -> Option<i32> {
        let started = Instant::now();
        loop {
            self.follow();
            if let Some(ended) = self.ended {
                return ended.code();
            }
            assert!(started.elapsed() < PATIENCE, "code-code did not end:\n{}", self.text());
            std::thread::sleep(PAUSE);
        }
    }
}

/// The variables of the code-codes in `home`.
fn variables(home: &Home) -> HashMap<String, String> {
    environment(&home.root).map(|(name, value)| (name.to_owned(), value.to_string_lossy().into_owned())).into()
}

/// Wait until `code-code status` in `home` succeeds, or fails, as `runs` says.
fn wait_until(runs: bool, home: &Home) {
    let started = Instant::now();
    let status = || Command::new(CODE_CODE).arg("status").envs(environment(&home.root)).stdout(Stdio::null()).stderr(Stdio::null()).status().unwrap();
    while status().success() != runs {
        assert!(started.elapsed() < PATIENCE, "code-code runs is not {runs}");
        std::thread::sleep(PAUSE);
    }
}

#[test]
fn a_shell_waits_for_what_a_command_says_and_for_its_code() {
    let mut help = Terminal::run(&["--help"], HashMap::new());
    assert_eq!(help.wait_for_end(), Some(0));
    help.wait_for("Open the terminal UI in this terminal");
    let mut mistyped = Terminal::run(&["tui", "not-there"], HashMap::new());
    assert_eq!(mistyped.wait_for_end(), Some(1));
    mistyped.wait_for("There is no file, folder or command not-there");
}

#[test]
fn what_a_command_says_goes_where_a_program_wants_it() {
    let help = Command::new(CODE_CODE).arg("--help").output().unwrap();
    let said = String::from_utf8(help.stdout).unwrap();
    assert!(help.status.success() && said.contains("Open the terminal UI in this terminal"), "{said}");
    let mistyped = Command::new(CODE_CODE).arg("statsu").output().unwrap();
    let said = String::from_utf8(mistyped.stderr).unwrap();
    assert!(mistyped.status.code() == Some(1) && said.contains("statsu"), "{said}");
}

#[test]
fn the_terminal_ui_shows_a_folder_until_it_is_quit() {
    let Some((home, _turn)) = serving_home() else {
        return;
    };
    let api = home.root.join("home/work/api");
    std::fs::write(api.join("readme.txt"), "Read me first").unwrap();
    let mut terminal = Terminal::run(&["tui", &api.to_string_lossy()], variables(&home));
    terminal.wait_for("readme.txt");
    // How busy the computer is, its disk last, before the title of the Projects panel.
    terminal.wait_for_any(&["▁ Projects", "▂ Projects", "▃ Projects", "▄ Projects", "▅ Projects", "▆ Projects", "▇ Projects", "█ Projects"]);
    // Ctrl+Q quits, and the service it started ends with it.
    terminal.press(b"\x11");
    assert_eq!(terminal.wait_for_end(), Some(0));
    wait_until(false, &home);
}

/// Elsewhere what a shell runs is code-code itself, which serves until it is stopped.
#[cfg(windows)]
#[test]
fn a_service_goes_on_without_the_terminal_it_was_started_in() {
    let Some((home, _turn)) = serving_home() else {
        return;
    };
    let mut terminal = Terminal::run(&["serve"], variables(&home));
    assert_eq!(terminal.wait_for_end(), Some(0));
    wait_until(true, &home);
    let mut stop = Terminal::run(&["stop"], variables(&home));
    assert_eq!(stop.wait_for_end(), Some(0));
    stop.wait_for("code-code stopped");
    wait_until(false, &home);
}
