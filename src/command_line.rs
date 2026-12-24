//! What `code-code` can be asked on the command line: the commands `--help` lists, and
//! those only programs run (agents' MCP bridge and hooks, `ssh`'s relay).

use std::path::PathBuf;

use clap::{Parser, Subcommand};

/// A minimal IDE for you and your coding agents, on the desktop, in a terminal or headless.
///
/// Without a command it opens the desktop app, or the terminal UI where there is no display.
#[derive(Debug, Parser)]
#[command(name = "code-code", bin_name = "code-code", version, args_conflicts_with_subcommands = true)]
pub struct CommandLine {
    #[command(subcommand)]
    command: Option<Command>,
    /// A project file or folder to open
    path: Option<PathBuf>,
    /// Pass an agent's MCP messages between stdio and the code-code running here.
    #[arg(long, hide = true)]
    mcp_stdio: bool,
    /// The chat thread the agent of `--mcp-stdio` works for.
    #[arg(long, hide = true, requires = "mcp_stdio")]
    thread: Option<String>,
    /// Pass another machine's connection between stdio and the code-code running here.
    #[arg(long, hide = true)]
    remote_stdio: bool,
    /// Print what the .NET plugin's parser sees of a solution.
    #[arg(long, hide = true, num_args = 0..=1, default_missing_value = ".")]
    dump: Option<PathBuf>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Open the desktop app
    Desktop {
        /// A project file or folder to open
        path: Option<PathBuf>,
    },
    /// Open the terminal UI in this terminal
    Tui {
        /// A project file or folder to open
        path: Option<PathBuf>,
    },
    /// Run without any UI, for agents, other machines and the phone, until stopped
    Serve {
        /// A project file or folder to open
        path: Option<PathBuf>,
        /// End with the last UI attached: a UI started it.
        #[arg(long, hide = true)]
        for_ui: bool,
    },
    /// Show the code-code running on this machine and its projects
    Status,
    /// Stop the code-code running on this machine
    Stop {
        /// Throw unsaved changes away
        #[arg(long)]
        discard: bool,
    },
    /// Install the latest release
    Update,
    /// Print what the user has open, for an agent's prompt hook.
    #[command(hide = true)]
    Context {
        project: Option<String>,
    },
    /// Run as a hook of a coding agent.
    #[command(hide = true)]
    Hook {
        #[command(subcommand)]
        hook: Hook,
    },
}

#[derive(Debug, Subcommand)]
enum Hook {
    /// After the agent wrote a file: report the errors in it.
    PostEdit,
}

/// What the command line asks code-code to do.
#[derive(Debug, PartialEq, Eq)]
pub enum Request {
    Desktop(Option<PathBuf>),
    Tui(Option<PathBuf>),
    Serve { open: Option<PathBuf>, for_ui: bool },
    Status,
    Stop { discard: bool },
    Update,
    Context(Option<String>),
    PostEditHook,
    McpStdio { thread: Option<String> },
    RemoteStdio,
    Dump(PathBuf),
}

/// What a request does with the terminal it is made in.
#[derive(Debug, PartialEq, Eq)]
pub enum TerminalUse {
    /// It goes on without it: a window of its own, or a service.
    Unused,
    /// It shows the person at the terminal something.
    Shows,
    /// Its input and output are another program's.
    Pipes,
}

impl Request {
    pub fn terminal_use(&self) -> TerminalUse {
        match self {
            Self::Desktop(_) | Self::Serve { .. } => TerminalUse::Unused,
            Self::Tui(_) | Self::Status | Self::Stop { .. } | Self::Update | Self::Dump(_) => TerminalUse::Shows,
            Self::Context(_) | Self::PostEditHook | Self::McpStdio { .. } | Self::RemoteStdio => TerminalUse::Pipes,
        }
    }
}

impl CommandLine {
    /// What is asked; fails when it is to open what is not there.
    pub fn request(self) -> anyhow::Result<Request> {
        if self.mcp_stdio {
            return Ok(Request::McpStdio { thread: self.thread });
        }
        if self.remote_stdio {
            return Ok(Request::RemoteStdio);
        }
        if let Some(solution) = self.dump {
            return Ok(Request::Dump(solution));
        }
        Ok(match self.command {
            Some(Command::Desktop { path }) => Request::Desktop(existing(path)?),
            Some(Command::Tui { path }) => Request::Tui(existing(path)?),
            Some(Command::Serve { path, for_ui }) => Request::Serve { open: existing(path)?, for_ui },
            Some(Command::Status) => Request::Status,
            Some(Command::Stop { discard }) => Request::Stop { discard },
            Some(Command::Update) => Request::Update,
            Some(Command::Context { project }) => Request::Context(project),
            Some(Command::Hook { hook: Hook::PostEdit }) => Request::PostEditHook,
            None if shows_desktop() => Request::Desktop(existing(self.path)?),
            None => Request::Tui(existing(self.path)?),
        })
    }
}

/// `path`, a file or folder to open, if one is given; fails when it is not there, which a
/// mistyped command is too.
fn existing(path: Option<PathBuf>) -> anyhow::Result<Option<PathBuf>> {
    if let Some(path) = &path {
        anyhow::ensure!(path.exists(), "There is no file, folder or command {}: see `code-code --help`", path.display());
    }
    Ok(path)
}

/// Whether `code-code` alone opens the desktop app: this install has it, and there is a
/// display to open it on.
fn shows_desktop() -> bool {
    cfg!(feature = "desktop") && has_display()
}

/// Whether there is a display server to open a window on.
#[cfg(all(unix, not(target_os = "macos")))]
fn has_display() -> bool {
    ["WAYLAND_DISPLAY", "DISPLAY"].iter().any(|name| std::env::var_os(name).is_some_and(|display| !display.is_empty()))
}

/// Whether there is a display to open a window on: there always is, except over `ssh`.
#[cfg(not(all(unix, not(target_os = "macos"))))]
fn has_display() -> bool {
    std::env::var_os("SSH_CONNECTION").is_none()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use clap::{CommandFactory as _, Parser as _};

    use super::{CommandLine, Request, TerminalUse};

    fn request(args: &[&str]) -> anyhow::Result<Request> {
        CommandLine::try_parse_from(["code-code"].iter().chain(args))?.request()
    }

    #[test]
    fn the_command_line_is_well_formed() {
        CommandLine::command().debug_assert();
    }

    #[test]
    fn a_ui_or_the_service_opens_a_path_that_is_there() {
        let here = || Some(PathBuf::from("."));
        assert_eq!(request(&["desktop", "."]).unwrap(), Request::Desktop(here()));
        assert_eq!(request(&["tui", "."]).unwrap(), Request::Tui(here()));
        assert_eq!(request(&["serve"]).unwrap(), Request::Serve { open: None, for_ui: false });
        assert!(matches!(request(&["."]).unwrap(), Request::Desktop(path) | Request::Tui(path) if path == here()));
    }

    #[test]
    fn a_mistyped_command_opens_nothing() {
        let refused = request(&["statsu"]).unwrap_err().to_string();
        assert!(refused.contains("statsu") && refused.contains("--help"), "{refused}");
        assert!(request(&["--nonsense"]).is_err());
        assert!(request(&["tui", "not-there"]).is_err());
    }

    #[test]
    fn programs_run_it_as_they_always_did() {
        assert_eq!(request(&["--mcp-stdio"]).unwrap(), Request::McpStdio { thread: None });
        assert_eq!(request(&["--mcp-stdio", "--thread", "t1"]).unwrap(), Request::McpStdio { thread: Some("t1".into()) });
        assert_eq!(request(&[code_code_remote::RELAY_ARG]).unwrap(), Request::RemoteStdio);
        assert_eq!(request(&["serve", code_code_remote::FOR_UI_ARG]).unwrap(), Request::Serve { open: None, for_ui: true });
        assert_eq!(request(&["hook", "post-edit"]).unwrap(), Request::PostEditHook);
        assert_eq!(request(&["context", "shop"]).unwrap(), Request::Context(Some("shop".into())));
        assert_eq!(request(&["--dump"]).unwrap(), Request::Dump(PathBuf::from(".")));
    }

    #[test]
    fn a_shell_waits_for_what_works_in_its_terminal() {
        let terminal_use = |args: &[&str]| request(args).unwrap().terminal_use();
        assert_eq!(terminal_use(&["tui", "."]), TerminalUse::Shows);
        assert_eq!(terminal_use(&["status"]), TerminalUse::Shows);
        assert_eq!(terminal_use(&["desktop"]), TerminalUse::Unused);
        assert_eq!(terminal_use(&["serve"]), TerminalUse::Unused);
        assert_eq!(terminal_use(&["--mcp-stdio"]), TerminalUse::Pipes);
        assert_eq!(terminal_use(&[code_code_remote::RELAY_ARG]), TerminalUse::Pipes);
    }

    #[test]
    fn a_stop_throws_nothing_away_unless_told_to() {
        assert_eq!(request(&["stop"]).unwrap(), Request::Stop { discard: false });
        assert_eq!(request(&["stop", "--discard"]).unwrap(), Request::Stop { discard: true });
    }
}
