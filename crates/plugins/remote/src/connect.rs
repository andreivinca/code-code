//! How this machine reaches the code-code of another one over ssh, without
//! needing anything on that machine's `PATH` when a code-code already runs there:
//!
//! 1. Ask the machine's shell what it is (PowerShell, cmd or a POSIX shell); one
//!    command answers differently in each.
//! 2. Read, in that shell's words, where the code-code running there takes
//!    connections: the port and token of its `remote.json` ([`Endpoint`]).
//! 3. When one runs, `ssh -W` carries the connection to that port; the token goes first.
//! 4. Otherwise ssh runs code-code's relay there (`code-code --remote-stdio`, or
//!    where the user said code-code is), which starts one without a window.
//!
//! A connection counts once the other code-code answered this one's Hello.

use std::ffi::OsString;
use std::io::{BufReader, Read, Write};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use code_code_core::process::windowless;
use code_code_remote_protocol::endpoint::Endpoint;
use code_code_remote_protocol::shell::{PROBE, Shell, says_program_missing};
use code_code_remote_protocol::{self as protocol, RELAY_ARG};
use serde_json::Value;

/// How long the code-code running on the machine gets to answer the Hello.
const RUNNING_ANSWERS_WITHIN: Duration = Duration::from_secs(15);

/// How long the relay gets to answer the Hello: more than it waits for a code-code
/// it starts there.
const RELAY_ANSWERS_WITHIN: Duration = Duration::from_secs(60);

/// How to run `ssh` to one machine.
#[derive(Clone)]
pub(crate) struct Ssh {
    /// The machine, as `ssh` names it.
    machine: String,
    /// Set for every `ssh` run, so that it asks for passwords through code-code.
    env: Vec<(OsString, OsString)>,
}

/// A connection made: the `ssh` process carrying it, and the other code-code's
/// answer to the Hello.
pub(crate) struct Connected {
    pub(crate) child: Child,
    pub(crate) stdin: ChildStdin,
    pub(crate) stdout: BufReader<ChildStdout>,
    pub(crate) stderr: Option<ChildStderr>,
    pub(crate) welcome: Value,
}

/// Why a connection was not made, or ended.
#[derive(Clone)]
pub(crate) struct Ending {
    pub(crate) reason: String,
    /// No code-code runs on the machine, and there is none where ssh looked for one.
    pub(crate) program_missing: bool,
}

impl Ending {
    pub(crate) fn because(reason: impl Into<String>) -> Self {
        Self { reason: reason.into(), program_missing: false }
    }
}

impl Ssh {
    pub(crate) fn new(machine: &str, env: Vec<(OsString, OsString)>) -> Self {
        Self { machine: machine.to_string(), env }
    }

    pub(crate) fn machine(&self) -> &str {
        &self.machine
    }

    /// `ssh`, without a console window on Windows; the machine's name is left to add. It
    /// ends once the machine stays silent, also in the middle of a command: a network that
    /// went away says nothing by itself.
    pub(crate) fn command(&self) -> Command {
        let mut command = windowless("ssh");
        command.args(["-o", "ConnectTimeout=15", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3"]);
        command.envs(self.env.iter().map(|(key, value)| (key, value)));
        command
    }

    /// Run `remote` there and wait; what it printed, or why it failed.
    fn run(&self, remote: &str) -> Result<String, String> {
        let output = self
            .command()
            .args(["-T", &self.machine, "--", remote])
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("Could not run ssh: {error}"))?;
        match output.status.success() {
            true => Ok(String::from_utf8_lossy(&output.stdout).into_owned()),
            false => Err(last_line(&String::from_utf8_lossy(&output.stderr)).unwrap_or_else(|| format!("ssh to {} failed", self.machine))),
        }
    }
}

/// Connect to the code-code of `ssh`'s machine, saying `hello` first. `authenticated`
/// runs once the machine let ssh in. `program` is how to run code-code there when
/// none runs yet.
pub(crate) fn connect(ssh: &Ssh, program: &str, hello: &Value, authenticated: impl Fn()) -> Result<Connected, Ending> {
    let shell = Shell::of(&ssh.run(PROBE).map_err(Ending::because)?);
    authenticated();
    if let Some(endpoint) = read_endpoint(ssh, shell) {
        let mut direct = ssh.command();
        direct.args(["-W", &format!("127.0.0.1:{}", endpoint.port), &ssh.machine]);
        if let Ok(connected) = open(direct, &endpoint.greeting(), hello, RUNNING_ANSWERS_WITHIN) {
            return Ok(connected);
        }
    }
    let mut relay = ssh.command();
    relay.args(["-T", &ssh.machine, "--", &shell.command(program), RELAY_ARG]);
    open(relay, "", hello, RELAY_ANSWERS_WITHIN).map_err(|said| match says_program_missing(&said) {
        true => Ending { reason: format!("No code-code runs on {}, and {program} is not there", ssh.machine), program_missing: true },
        false => Ending::because(last_line(&said).unwrap_or_else(|| "the connection closed".to_string())),
    })
}

/// Where the code-code running on the machine takes connections, if one runs.
fn read_endpoint(ssh: &Ssh, shell: Shell) -> Option<Endpoint> {
    let text = ssh.run(shell.read_endpoint()).ok()?;
    serde_json::from_str(text.trim()).ok()
}

/// Start `command`, a connection to a code-code, and say `hello` (after `greeting`, for a
/// code-code's own port). The connection, once it answered; else what ssh said, or that
/// nothing answered `within` the time it had.
fn open(mut command: Command, greeting: &str, hello: &Value, within: Duration) -> Result<Connected, String> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Could not run ssh: {error}"))?;
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err("ssh has no input or output".to_string());
    };
    let mut stderr = child.stderr.take();
    let child = Arc::new(Mutex::new(child));
    let (answered, waiting) = mpsc::channel::<()>();
    let watchdog = watchdog(child.clone(), waiting, within);
    let said_hello = stdin.write_all(greeting.as_bytes()).and_then(|()| protocol::write(&mut stdin, hello));
    let mut stdout = BufReader::new(stdout);
    let welcome = match said_hello {
        Ok(()) => protocol::read(&mut stdout),
        Err(error) => Err(error),
    };
    let _ = answered.send(());
    let timed_out = watchdog.join().unwrap_or(false);
    let Ok(child) = Arc::try_unwrap(child) else {
        return Err("ssh is still in use".to_string());
    };
    let mut child = child.into_inner().unwrap_or_else(PoisonError::into_inner);
    match welcome {
        Ok(Some(welcome)) if !timed_out => Ok(Connected { child, stdin, stdout, stderr, welcome }),
        _ => {
            end(&mut child);
            if timed_out {
                return Err(format!("code-code did not answer within {} seconds", within.as_secs()));
            }
            Err(said(&mut stderr))
        }
    }
}

/// Kill `child` unless `waiting` hears, `within` the time it has, that the other
/// code-code answered; the thread gives whether it ran out of time.
fn watchdog(child: Arc<Mutex<Child>>, waiting: mpsc::Receiver<()>, within: Duration) -> JoinHandle<bool> {
    std::thread::spawn(move || {
        let timed_out = waiting.recv_timeout(within) == Err(RecvTimeoutError::Timeout);
        if timed_out {
            let _ = child.lock().unwrap_or_else(PoisonError::into_inner).kill();
        }
        timed_out
    })
}

/// End `child`, an `ssh` process, and wait until it is gone.
pub(crate) fn end(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// What `ssh` said on `stderr` until it ended; nothing when it has none.
pub(crate) fn said(stderr: &mut Option<ChildStderr>) -> String {
    let mut said = String::new();
    if let Some(stderr) = stderr.as_mut() {
        let _ = stderr.read_to_string(&mut said);
    }
    said
}

/// The last line of what a program said, if it said anything.
pub(crate) fn last_line(said: &str) -> Option<String> {
    said.trim().lines().last().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::Ssh;

    #[test]
    fn ssh_gives_up_on_a_machine_that_stays_silent() {
        let command = Ssh::new("box", Vec::new()).command();
        let args: Vec<_> = command.get_args().collect();
        for option in ["ConnectTimeout=15", "ServerAliveInterval=15", "ServerAliveCountMax=3"] {
            assert!(args.windows(2).any(|pair| pair[0] == "-o" && pair[1] == option), "{option}");
        }
    }
}
