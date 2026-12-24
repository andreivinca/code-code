//! The code-code that runs on this machine: finding it where it says it is ([`CoreAddress`]),
//! starting one (`code-code serve`) when none runs, and asking it something from the command line.

use std::fs::File;
use std::io::{BufReader, ErrorKind, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use code_code_core::core_seat::CoreAddress;
use code_code_core::paths;
use code_code_core::plugin::remote::{RemoteProjectInfo, this_computer};
use code_code_remote_protocol::calls::{self, Call};
use code_code_remote_protocol::{self as protocol, ClientMessage, ServerMessage, Welcome};

use crate::connect::last_line;

/// How long a code-code started here gets to take connections.
const START_TIMEOUT: Duration = Duration::from_secs(30);

/// How long another code-code, started here at the same time, gets to take connections.
const STARTED_ELSEWHERE: Duration = Duration::from_secs(5);

/// How long the code-code running here gets to answer, and to end once it said it does.
const ANSWERS_WITHIN: Duration = Duration::from_secs(30);

/// The argument of `code-code serve` that has it end with the last UI attached: how a UI
/// starts one.
pub const FOR_UI_ARG: &str = "--for-ui";

/// For whom a code-code is started here when none runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StartedFor {
    /// A UI of this machine: it ends with the last one attached.
    Ui,
    /// Another machine, or the phone: it goes on until it is stopped.
    OtherMachine,
}

/// A connection to the code-code running on this machine, which said who it is.
pub struct Running {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
    welcome: Welcome,
    next_request: u64,
}

impl Running {
    /// The code-code running here; `None` when none runs.
    pub fn find() -> anyhow::Result<Option<Self>> {
        let Some(mut writer) = connect() else {
            return Ok(None);
        };
        writer.set_read_timeout(Some(ANSWERS_WITHIN))?;
        let mut reader = BufReader::new(writer.try_clone()?);
        let welcomed = protocol::write(&mut writer, &protocol::hello(&this_computer())).map_err(anyhow::Error::from).and_then(|()| read(&mut reader));
        match welcomed {
            Ok(Some(ServerMessage::Welcome(welcome))) => Ok(Some(Self { reader, writer, welcome, next_request: 1 })),
            Err(error) if has_timed_out(&error) => anyhow::bail!("The code-code running here does not answer"),
            // What took the port of a code-code that was killed does not take its token.
            _ => Ok(None),
        }
    }

    /// What it said of itself.
    pub fn welcome(&self) -> &Welcome {
        &self.welcome
    }

    /// The projects it has open.
    pub fn projects(&mut self) -> anyhow::Result<Vec<RemoteProjectInfo>> {
        self.call(calls::list_projects())
    }

    /// End it, waiting until it has ended. Fails when it has something unsaved, unless
    /// `discard` says to throw that away.
    pub fn stop(mut self, discard: bool) -> anyhow::Result<()> {
        self.call(calls::stop(discard))?;
        let asked = Instant::now();
        while is_reachable() {
            anyhow::ensure!(asked.elapsed() < ANSWERS_WITHIN, "code-code was asked to stop, and still runs");
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }

    /// What `call` asks of it.
    fn call<T>(&mut self, call: Call<T>) -> anyhow::Result<T> {
        call.ensure_spoken(&self.welcome.peer)?;
        let (request, answer) = call.split();
        let asked = self.next_request;
        self.next_request += 1;
        protocol::write(&mut self.writer, &protocol::encode(&ClientMessage::Request { id: asked, request })?)?;
        while let Some(message) = read(&mut self.reader)? {
            if let ServerMessage::Response { id, result } = message
                && id == asked
            {
                return answer(result.map_err(anyhow::Error::msg)?);
            }
        }
        anyhow::bail!("The code-code running here ended before it answered")
    }
}

/// What the code-code running here says next; `None` once it ended the connection.
fn read(reader: &mut BufReader<TcpStream>) -> anyhow::Result<Option<ServerMessage>> {
    Ok(protocol::read(reader)?.map(protocol::decode).transpose()?)
}

/// Whether reading from the code-code running here failed because it said nothing in time.
fn has_timed_out(error: &anyhow::Error) -> bool {
    error.downcast_ref::<std::io::Error>().is_some_and(|error| matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut))
}

/// Whether something takes connections where the code-code running here said it does.
fn is_reachable() -> bool {
    connect().is_some()
}

/// A connection to the code-code running here, past its token.
fn connect() -> Option<TcpStream> {
    let address = CoreAddress::read()?;
    let mut stream = TcpStream::connect(("127.0.0.1", address.port)).ok()?;
    writeln!(stream, "{}", address.token).ok()?;
    Some(stream)
}

/// A connection to the code-code running here, past its token. When none runs, or comes back
/// within `patience`, this starts one without a window for `started_for`.
pub(crate) fn connect_or_start(patience: Duration, started_for: StartedFor) -> anyhow::Result<TcpStream> {
    if let Some(stream) = connect_within(patience, || true) {
        return Ok(stream);
    }
    let log = serve_log()?;
    let mut server = start_server(File::create(&log)?, started_for)?;
    let mut runs = || matches!(server.try_wait(), Ok(None));
    // A server that ends at once may have found another one just started.
    if let Some(stream) = connect_within(START_TIMEOUT, &mut runs).or_else(|| connect_within(STARTED_ELSEWHERE, || true)) {
        return Ok(stream);
    }
    anyhow::ensure!(!runs(), "code-code serve did not start within {} seconds", START_TIMEOUT.as_secs());
    let said = std::fs::read_to_string(&log).unwrap_or_default();
    anyhow::bail!("code-code serve ended: {}", last_line(&said).unwrap_or_else(|| "it said nothing".to_string()))
}

/// Where what the code-code started here last said is kept.
fn serve_log() -> anyhow::Result<PathBuf> {
    let dir = paths::config_dir().ok_or_else(|| anyhow::anyhow!("There is no folder for code-code's settings"))?;
    std::fs::create_dir_all(&dir)?;
    Ok(dir.join("serve.log"))
}

/// Start `code-code serve` for `started_for` as a process of its own, saying what it says in
/// `log`.
fn start_server(log: File, started_for: StartedFor) -> anyhow::Result<Child> {
    let mut command = Command::new(std::env::current_exe()?);
    command.arg("serve").stdin(Stdio::null()).stdout(Stdio::null()).stderr(log);
    if started_for == StartedFor::Ui {
        command.arg(FOR_UI_ARG);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(code_code_core::process::CREATE_NO_WINDOW | code_code_core::process::DETACHED_PROCESS);
    }
    Ok(command.spawn()?)
}

/// A connection to the code-code running here, tried again until `within` has passed or
/// `worthwhile` says to stop.
fn connect_within(within: Duration, mut worthwhile: impl FnMut() -> bool) -> Option<TcpStream> {
    let started = Instant::now();
    loop {
        if let Some(stream) = connect() {
            return Some(stream);
        }
        if started.elapsed() >= within || !worthwhile() {
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
