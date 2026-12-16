//! Reaching the host: its bridge (`agent-chat-host bridge`) run as a child
//! process, on this computer or through `ssh` on another. Either way the
//! bridge carries the host's connection over its stdin and stdout, and
//! `loft_client` speaks the same frames as over the host's socket. A program
//! that reaches the host its own way (code-code, through its connection to
//! the machine) hands the chat a [`Link`] instead.

use anyhow::{Context as _, Result, bail};
use loft_client::{Client, ClientEvent};
use loft_protocol::ClientKind;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite};
use tokio::process::Command;
use tokio::sync::mpsc;

/// How long the bridge (and SSH before it) has to answer the handshake.
const HANDSHAKE: Duration = Duration::from_secs(45);

/// Where the host runs.
#[derive(Debug, Clone)]
pub enum Where {
    /// This computer: `host_bin` is the host's executable.
    Here { host_bin: String },
    /// Another computer, through `ssh <destination>`; `host_bin` is the
    /// host's executable there.
    Ssh {
        destination: String,
        host_bin: String,
    },
    /// The computer named `machine` (`None` for this one), reached through
    /// `link`, which opens each connection to its host.
    Linked {
        machine: Option<String>,
        /// What tells the computer from the others reached the same way, for
        /// what is asked of its host besides the chat (its images); `machine`
        /// when `None`. Two computers may share a name, never this.
        id: Option<String>,
        link: Linked,
    },
}

/// A byte stream to the host, carrying its frames both ways.
pub trait HostStream: AsyncRead + AsyncWrite + Send + Unpin {}

impl<T: AsyncRead + AsyncWrite + Send + Unpin> HostStream for T {}

/// A connection to the host that a [`Link`] opened.
pub type Stream = Box<dyn HostStream>;

/// Another program's way to the host: it opens each connection itself.
pub trait Link: Send + Sync {
    /// A new connection to the host, which is started if it isn't running.
    fn open(&self) -> Pin<Box<dyn Future<Output = Result<Stream>> + Send>>;
}

/// A [`Link`], as [`Where`] holds it.
#[derive(Clone)]
pub struct Linked(pub Arc<dyn Link>);

impl fmt::Debug for Linked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Linked")
    }
}

/// The host's executable on another computer, unless told otherwise: the
/// one on that computer's `PATH`.
pub const HOST_BIN: &str = "agent-chat-host";

impl Where {
    /// This computer, or `ssh <destination>` when one is given. Without
    /// `host_bin`, the host is the one built beside this program (they
    /// come together), else the one on `PATH`; on another computer, the
    /// one on its `PATH`.
    pub fn new(ssh: Option<String>, host_bin: Option<String>) -> Self {
        match ssh {
            Some(destination) => Where::Ssh {
                destination,
                host_bin: host_bin.unwrap_or_else(|| HOST_BIN.to_owned()),
            },
            None => Where::Here {
                host_bin: host_bin.unwrap_or_else(host_beside_this_program),
            },
        }
    }

    /// The computer the host runs on, for people; `None` for this one.
    pub fn machine(&self) -> Option<&str> {
        match self {
            Where::Here { .. } => None,
            Where::Ssh { destination, .. } => Some(destination),
            Where::Linked { machine, .. } => machine.as_deref(),
        }
    }

    /// What tells the computer the host runs on from the others the app
    /// reaches, for what is asked of its host besides the chat; `None` for this one.
    pub fn route(&self) -> Option<&str> {
        match self {
            Where::Here { .. } => None,
            Where::Ssh { destination, .. } => Some(destination),
            Where::Linked { machine, id, .. } => id.as_deref().or(machine.as_deref()),
        }
    }
}

/// `agent-chat-host` in this program's folder, if it is there.
fn host_beside_this_program() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|exe| {
            let host = exe
                .parent()?
                .join(format!("{HOST_BIN}{}", std::env::consts::EXE_SUFFIX));
            host.is_file().then(|| host.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| HOST_BIN.to_owned())
}

/// Connect to the host, starting it if it isn't running, as a client of
/// `kind` built as `build`.
pub async fn connect(
    place: &Where,
    kind: ClientKind,
    build: &str,
) -> Result<(Client, mpsc::UnboundedReceiver<ClientEvent>)> {
    let command = match place {
        Where::Here { host_bin } => here_command(host_bin),
        Where::Ssh {
            destination,
            host_bin,
        } => ssh_command(destination, host_bin)?,
        Where::Linked { link, .. } => return connect_linked(link, kind, build).await,
    };
    connect_bridge(command, kind, build).await
}

/// Connect through a connection `link` opens.
async fn connect_linked(
    link: &Linked,
    kind: ClientKind,
    build: &str,
) -> Result<(Client, mpsc::UnboundedReceiver<ClientEvent>)> {
    let stream = link.0.open().await?;
    match tokio::time::timeout(HANDSHAKE, Client::connect_over(stream, kind, build, &[])).await {
        Ok(connection) => connection,
        Err(_) => bail!("the host didn't answer in time"),
    }
}

/// Connect through the bridge `command` runs.
async fn connect_bridge(
    mut command: Command,
    kind: ClientKind,
    build: &str,
) -> Result<(Client, mpsc::UnboundedReceiver<ClientEvent>)> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("couldn't start the host's bridge")?;
    let (Some(stdin), Some(stdout), Some(mut stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        bail!("couldn't talk to the host's bridge");
    };
    let stream = tokio::io::join(stdout, stdin);
    let handshake =
        tokio::time::timeout(HANDSHAKE, Client::connect_over(stream, kind, build, &[])).await;
    match handshake {
        Ok(Ok(connection)) => {
            // The bridge lives as long as the connection.
            tokio::spawn(async move {
                let _ = child.wait().await;
            });
            Ok(connection)
        }
        Ok(Err(err)) => {
            let said = read_all(&mut stderr).await;
            Err(err).context(said)
        }
        Err(_) => {
            let _ = child.kill().await;
            let said = read_all(&mut stderr).await;
            bail!("the host didn't answer in time. {said}")
        }
    }
}

/// `agent-chat-host bridge` on this computer.
fn here_command(host_bin: &str) -> Command {
    let mut command = Command::new(host_bin);
    command.arg("bridge");
    command
}

/// `agent-chat-host bridge` on another computer, through SSH.
fn ssh_command(destination: &str, host_bin: &str) -> Result<Command> {
    if !loft_client::valid_destination(destination) {
        bail!("“{destination}” isn't an SSH host");
    }
    // No terminal: SSH never stops to ask for a password or to accept
    // an unknown host key; it fails and says why on stderr.
    let mut command = Command::new("ssh");
    command.args([
        "-T",
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=15",
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=3",
        "--",
        destination,
        &format!("{} bridge", remote_path(host_bin)),
    ]);
    Ok(command)
}

/// `path` as one word for the remote computer's shell, a leading `~/`
/// left for that shell to make the home folder there.
fn remote_path(path: &str) -> String {
    match path.strip_prefix("~/") {
        Some(rest) => format!("~/{}", shell_quote(rest)),
        None => shell_quote(path),
    }
}

/// `text` as one word for the remote computer's shell.
fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// What the bridge (or SSH) said on stderr before it ended.
async fn read_all(stderr: &mut tokio::process::ChildStderr) -> String {
    let mut said = String::new();
    let _ = tokio::time::timeout(Duration::from_secs(2), stderr.read_to_string(&mut said)).await;
    said.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_remote_path_is_one_word() {
        assert_eq!(
            shell_quote("/opt/agent chat/host"),
            "'/opt/agent chat/host'"
        );
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
    }

    #[test]
    fn a_remote_home_is_the_home_there() {
        assert_eq!(
            remote_path("~/.cargo/bin/agent-chat-host"),
            "~/'.cargo/bin/agent-chat-host'"
        );
        assert_eq!(remote_path("agent-chat-host"), "'agent-chat-host'");
    }
}
