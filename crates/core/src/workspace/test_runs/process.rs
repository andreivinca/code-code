//! The process of a test run: a command line in a shell, its two outputs read as one,
//! in the order they were written.

use std::io::{BufRead as _, BufReader, PipeReader};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::mpsc;
use std::time::Duration;

use anyhow::Context as _;
use smol::channel::{Receiver, Sender, bounded};

use crate::process::{kill_tree, shell};
use crate::terminal::Exit;

/// How many lines wait to be taken before the command waits too.
const LINES_AHEAD: usize = 4096;

/// How long the output is still read once the command ended: what it left running in the
/// background (a build server) can keep it open for good.
const OUTPUT_AFTER_END: Duration = Duration::from_secs(1);

/// What comes of the process.
pub(super) enum Heard {
    /// A line of its output, without its line ending.
    Line(String),
    Ended(Exit),
}

impl Heard {
    pub(super) fn line(&self) -> Option<&str> {
        match self {
            Heard::Line(line) => Some(line),
            Heard::Ended(_) => None,
        }
    }
}

/// The process while it runs. Dropping it ends it, with all it started.
pub(super) struct TestProcess {
    pid: u32,
    running: bool,
}

impl TestProcess {
    /// Run `command_line` in `dir`, with the folders `tools` searched for programs after
    /// those of the `PATH`.
    pub(super) fn start(command_line: &str, dir: &Path, tools: &[PathBuf]) -> anyhow::Result<(Self, Receiver<Heard>)> {
        let (output, written) = std::io::pipe().context("Could not read the command's output")?;
        let mut command = shell(command_line);
        command.current_dir(dir).stdout(written.try_clone()?).stderr(written).env("PATH", path_with(tools)?);
        let child = command.spawn().with_context(|| format!("Could not run {command_line}"))?;
        // The command holds the pipe's other end, which must close with the process.
        drop(command);
        let pid = child.id();
        let (heard, hears) = bounded(LINES_AHEAD);
        let (all_read, reading) = mpsc::channel();
        let lines = heard.clone();
        std::thread::spawn(move || {
            read_lines(output, &lines);
            let _ = all_read.send(());
        });
        std::thread::spawn(move || wait_for(child, &reading, &heard));
        Ok((Self { pid, running: true }, hears))
    }

    /// The process ended by itself: nothing is left to end.
    pub(super) fn ended(mut self) {
        self.running = false;
    }
}

impl Drop for TestProcess {
    fn drop(&mut self) {
        if self.running {
            kill_tree(self.pid);
        }
    }
}

/// The `PATH`, then `tools`.
fn path_with(tools: &[PathBuf]) -> anyhow::Result<std::ffi::OsString> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs: Vec<PathBuf> = std::env::split_paths(&path).chain(tools.iter().cloned()).collect();
    std::env::join_paths(dirs).context("The PATH cannot hold the folders of the project's tools")
}

/// Hand each line of `output` to `heard` until it ends or nobody listens.
fn read_lines(output: PipeReader, heard: &Sender<Heard>) {
    let mut output = BufReader::new(output);
    let mut line = Vec::new();
    while output.read_until(b'\n', &mut line).is_ok_and(|read| read > 0) {
        let text = String::from_utf8_lossy(&line);
        if heard.send_blocking(Heard::Line(text.trim_end_matches(['\r', '\n']).to_string())).is_err() {
            return;
        }
        line.clear();
    }
}

/// Say how `child` ended, after what it printed.
fn wait_for(mut child: Child, reading: &mpsc::Receiver<()>, heard: &Sender<Heard>) {
    let exit = child.wait().ok().and_then(|status| status.code()).map_or(Exit::Killed, Exit::Code);
    let _ = reading.recv_timeout(OUTPUT_AFTER_END);
    let _ = heard.send_blocking(Heard::Ended(exit));
}
