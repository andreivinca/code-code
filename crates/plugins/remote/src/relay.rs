//! `code-code --remote-stdio` ([`RELAY_ARG`]): what `ssh` runs on the machine a
//! project is on, never a person (like VS Code's remote server). It
//! connects to the code-code running there (starting `code-code serve` when none
//! is) and passes bytes between it and its own stdin and stdout, which `ssh`
//! carries to the other machine.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::endpoint::Endpoint;

/// The argument that makes code-code the relay; the app hands it to [`attach_stdio`].
pub const RELAY_ARG: &str = "--remote-stdio";

/// How long a code-code started here gets to take connections.
const START_TIMEOUT: Duration = Duration::from_secs(30);

/// Pass stdin and stdout to the code-code running here until either side ends.
pub fn attach_stdio() -> anyhow::Result<()> {
    let mut stream = match connect() {
        Some(stream) => stream,
        None => {
            start_server()?;
            wait_for_server()?
        }
    };
    let mut from_server = stream.try_clone()?;
    let upstream = std::thread::spawn(move || {
        let _ = std::io::copy(&mut std::io::stdin().lock(), &mut stream);
        let _ = stream.shutdown(std::net::Shutdown::Write);
    });
    let mut stdout = std::io::stdout().lock();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = from_server.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        stdout.write_all(&buffer[..read])?;
        stdout.flush()?;
    }
    drop(upstream);
    Ok(())
}

/// A connection to the code-code running here, past its token.
fn connect() -> Option<TcpStream> {
    let endpoint = Endpoint::read()?;
    let mut stream = TcpStream::connect(("127.0.0.1", endpoint.port)).ok()?;
    stream.write_all(format!("{}\n", endpoint.token).as_bytes()).ok()?;
    Some(stream)
}

/// Start `code-code serve` on its own: it goes on when this connection ends.
fn start_server() -> anyhow::Result<()> {
    let mut command = Command::new(std::env::current_exe()?);
    command.arg("serve").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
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
    command.spawn()?;
    Ok(())
}

fn wait_for_server() -> anyhow::Result<TcpStream> {
    let started = Instant::now();
    while started.elapsed() < START_TIMEOUT {
        if let Some(stream) = connect() {
            return Ok(stream);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    anyhow::bail!("code-code serve did not start within {} seconds", START_TIMEOUT.as_secs())
}
