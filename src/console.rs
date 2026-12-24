//! `code-code.com`, which stands beside code-code.exe in the Windows packages. It is what a
//! shell there runs for `code-code`, as `.com` comes before `.exe`.
//!
//! code-code.exe is a windowed program, so that the desktop app opens without a console, and
//! a shell goes on without waiting for one. This is a console program: it runs code-code.exe
//! with its own command line, input and output, and ends with it, so the shell waits for the
//! terminal UI and for what a command prints. What goes on without the terminal it only starts.

mod command_line;

use std::process::{Command, Stdio};

use anyhow::Context as _;
use clap::Parser as _;
use command_line::{CommandLine, TerminalUse};

/// Whether the command line asks for something that goes on without the terminal. One that
/// cannot be read does not: code-code says there what is wrong with it.
fn leaves_terminal() -> bool {
    let request = CommandLine::try_parse().ok().and_then(|line| line.request().ok());
    request.is_some_and(|request| request.terminal_use() == TerminalUse::Unused)
}

/// Run the code-code beside this program, and return the code it ended with.
fn run() -> anyhow::Result<i32> {
    let program = std::env::current_exe()?.with_file_name(format!("code-code{}", std::env::consts::EXE_SUFFIX));
    let mut command = Command::new(&program);
    command.args(std::env::args_os().skip(1));
    let failed = || format!("Could not run {}", program.display());
    if leaves_terminal() {
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().with_context(failed)?;
        return Ok(0);
    }
    let ended = command.status().with_context(failed)?;
    Ok(ended.code().unwrap_or(1))
}

fn main() {
    let code = run().unwrap_or_else(|e| {
        eprintln!("{e:#}");
        1
    });
    std::process::exit(code);
}
