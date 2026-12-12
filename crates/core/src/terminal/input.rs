//! Encoding commands submitted to an existing interactive terminal process.

use std::borrow::Cow;

use alacritty_terminal::event_loop::Msg;

use super::{Exit, Source};

pub(super) fn send(source: &Source, exit: Option<Exit>, bytes: Vec<u8>) -> anyhow::Result<usize> {
    anyhow::ensure!(exit.is_none(), "This terminal's process has exited");
    let Source::Pty { notifier, .. } = source else {
        anyhow::bail!("This tab is debugger output only and cannot receive input");
    };
    let length = bytes.len();
    notifier.0.send(Msg::Input(Cow::Owned(bytes))).map_err(|_| anyhow::anyhow!("The terminal's input channel is closed"))?;
    Ok(length)
}

/// `text` with each line ending as the carriage return the Enter key sends.
pub(super) fn carriage_returns(text: &str) -> String {
    text.replace("\r\n", "\r").replace('\n', "\r")
}

pub(super) fn command_bytes(command: &str) -> Vec<u8> {
    let mut text = carriage_returns(command);
    if !text.ends_with('\r') {
        text.push('\r');
    }
    text.into_bytes()
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use alacritty_terminal::event::Event;
    use alacritty_terminal::event_loop::Notifier;
    use alacritty_terminal::vte::ansi::Processor;

    use super::{command_bytes, send};
    use crate::terminal::{Exit, Source, Terminal, TerminalKind};

    #[test]
    fn submits_commands_with_one_final_enter_and_native_terminal_line_endings() {
        assert_eq!(command_bytes("echo hello"), b"echo hello\r");
        assert_eq!(command_bytes("cd src\nls\r\n"), b"cd src\rls\r");
        assert_eq!(command_bytes("echo hello\r"), b"echo hello\r");
        assert_eq!(command_bytes("echo café"), "echo café\r".as_bytes());
    }

    #[test]
    fn output_only_and_exited_tabs_reject_input() {
        let output = Source::Output(Box::new(Processor::new()));
        assert!(send(&output, None, b"test\r".to_vec()).unwrap_err().to_string().contains("output only"));
        assert!(send(&output, Some(Exit::Code(0)), b"test\r".to_vec()).unwrap_err().to_string().contains("exited"));
    }

    #[test]
    fn real_terminal_preserves_shell_state_between_commands_and_accepts_raw_input() {
        let (program, args) = if cfg!(windows) {
            ("cmd.exe".to_string(), vec!["/D".into(), "/Q".into()])
        } else {
            ("/bin/sh".to_string(), Vec::new())
        };
        let (terminal, events) = Terminal::spawn(TerminalKind::Shell, "MCP terminal test", Some(crate::plugin::CommandLine { program, args }), std::env::temp_dir(), &[]).unwrap();
        let Source::Pty { notifier, .. } = &terminal.source else {
            unreachable!();
        };
        let source = Source::Pty { notifier: Notifier(notifier.0.clone()), pid: None };
        let (set, echo) = if cfg!(windows) {
            ("set CODE_CODE_MCP_TEST=roundtrip", "echo mcp_%CODE_CODE_MCP_TEST%")
        } else {
            ("CODE_CODE_MCP_TEST=roundtrip", "printf 'mcp_%s\\n' \"$CODE_CODE_MCP_TEST\"")
        };
        send(&source, None, command_bytes(set)).unwrap();
        send(&source, None, command_bytes(echo)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            while let Ok(event) = events.try_recv() {
                if let Event::PtyWrite(text) = event {
                    send(&source, None, text.into_bytes()).unwrap();
                }
            }
            let text: String = terminal.term.lock().renderable_content().display_iter.map(|cell| cell.cell.c).collect();
            if text.contains("mcp_roundtrip") {
                break;
            }
            assert!(Instant::now() < deadline, "The terminal did not execute the submitted commands; screen: {text}");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(send(&source, None, vec![3]).unwrap(), 1);
    }
}
