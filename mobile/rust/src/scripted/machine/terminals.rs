//! The shells of the scripted machine, and their screens as the phone watches them.

use std::collections::HashMap;

use anyhow::{Context as _, Result};
use code_code_core::terminal::{CellStyle, ScreenColor, ScreenLine, ScreenRun, TerminalScreen, TerminalSize};
use code_code_core::workspace::{Reply, TerminalAction};
use code_code_remote_protocol::screen::ScreenDelta;
use code_code_remote_protocol::{Response, ServerMessage};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::ScriptedMachine;
use super::serve::say;

/// A shell open in a project of the machine.
pub(super) struct Shell {
    pub(super) id: String,
    pub(super) title: String,
    /// The lines typed in it, each with Enter.
    pub(super) typed: Vec<String>,
    pub(super) line: String,
    pub(super) size: TerminalSize,
}

impl Shell {
    /// Its tab, as `list_terminals` lists it.
    pub(super) fn tab(&self) -> Value {
        json!({ "id": self.id, "title": self.title, "kind": "shell", "running": true, "accepts_input": true })
    }
}

impl ScriptedMachine {
    /// Do `action` in the shell watch `watch` follows, and send what it shows then.
    pub(super) fn terminal_frame(&self, watches: &HashMap<u64, String>, watch: u64, action: Option<TerminalAction>, out: &mpsc::UnboundedSender<Value>) -> Result<Response> {
        let id = watches.get(&watch).context("Not watching this shell")?;
        let mut state = self.inner.lock();
        let shell = state.shells.iter_mut().find(|s| s.id == *id).context("Shell closed")?;
        match action {
            Some(TerminalAction::Resize(size)) => shell.size = size,
            Some(TerminalAction::Paste(text)) => shell.line.push_str(&text),
            Some(TerminalAction::Type(bytes)) => {
                for ch in String::from_utf8(bytes)?.chars() {
                    match ch {
                        '\r' => shell.typed.push(std::mem::take(&mut shell.line)),
                        '\x7f' => { shell.line.pop(); }
                        '\x03' => shell.line.clear(),
                        ch => shell.line.push(ch),
                    }
                }
            }
            _ => {}
        }
        let frame = if shell.typed.last().is_some_and(|line| line == "exit") {
            state.shells.retain(|shell| shell.id != *id);
            None
        } else {
            let mut screen = TerminalScreen::default();
            for text in shell.typed.iter().chain([&shell.line]).map(|line| format!("$ {line}")) {
                let run = ScreenRun { len: text.len(), fg: ScreenColor::Foreground, bg: ScreenColor::Background, style: CellStyle::default() };
                screen.lines.push(ScreenLine { text, runs: vec![run] });
            }
            screen.lines.resize_with(shell.size.lines, ScreenLine::default);
            Some((shell.size, ScreenDelta::between(&TerminalScreen::default(), &screen)))
        };
        say(out, &ServerMessage::TerminalFrame { watch, frame });
        Ok(Response::Reply(Reply::Done))
    }
}
