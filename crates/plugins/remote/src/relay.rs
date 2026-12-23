//! `code-code --remote-stdio` ([`RELAY_ARG`](code_code_remote_protocol::RELAY_ARG)): what `ssh` runs on the machine a
//! project is on, never a person (like VS Code's remote server). It
//! connects to the code-code running there (starting `code-code serve` when none
//! is) and passes bytes between it and its own stdin and stdout, which `ssh`
//! carries to the other machine.

use std::io::{Read, Write};
use std::time::Duration;

use crate::running::{StartedFor, connect_or_start};

/// Pass stdin and stdout to the code-code running here until either side ends.
pub fn attach_stdio() -> anyhow::Result<()> {
    let mut stream = connect_or_start(Duration::ZERO, StartedFor::OtherMachine)?;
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
