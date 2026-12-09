//! Starting the debug adapter a plugin names: a program spoken to over its stdin
//! and stdout, or a server that takes a connection per debug session.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::anyhow;
use smol::channel::Receiver;

use super::client::{DapClient, DapMessage};
use crate::plugin::DebugAdapter;

/// How long a server adapter may take to listen once started.
const SERVER_START: Duration = Duration::from_secs(15);

/// The first session with a debug adapter that has just started.
pub struct AdapterSession {
    pub client: DapClient,
    pub messages: Receiver<DapMessage>,
    /// The server, when the adapter is one; it ends when this is dropped.
    pub server: Option<AdapterServer>,
}

/// A debug adapter that serves its sessions over TCP. Dropping it ends it, and
/// with it the programs it debugs.
pub struct AdapterServer {
    port: u16,
    /// The server's process id until it has exited.
    pid: Arc<Mutex<Option<u32>>>,
}

impl AdapterServer {
    /// Where to connect another session ([`DapClient::connect`]).
    pub fn port(&self) -> u16 {
        self.port
    }

    fn start(program: &Path, args: &[String], port: u16) -> anyhow::Result<Self> {
        let mut command = Command::new(program);
        command.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(crate::process::CREATE_NO_WINDOW);
        }
        let mut child = command.spawn().map_err(|e| anyhow!("Could not start {}: {e}", program.display()))?;
        let pid = Arc::new(Mutex::new(Some(child.id())));
        let exited = pid.clone();
        std::thread::spawn(move || {
            let _ = child.wait();
            *exited.lock().unwrap() = None;
        });
        Ok(Self { port, pid })
    }
}

impl Drop for AdapterServer {
    fn drop(&mut self) {
        if let Some(pid) = self.pid.lock().unwrap().take() {
            crate::process::kill_tree(pid);
        }
    }
}

/// Start `adapter` and open the first session with it. Blocks while a server
/// starts listening, so call it off the UI thread.
pub fn start_adapter(adapter: &DebugAdapter) -> anyhow::Result<AdapterSession> {
    match adapter {
        DebugAdapter::Stdio { program, args } => {
            let (client, messages) = DapClient::start(program, args)?;
            Ok(AdapterSession { client, messages, server: None })
        }
        DebugAdapter::Server { program, args, port } => {
            let server = AdapterServer::start(program, args, *port)?;
            let (client, messages) = DapClient::connect(*port, SERVER_START)?;
            Ok(AdapterSession { client, messages, server: Some(server) })
        }
    }
}

/// A TCP port of `127.0.0.1` no one listens on now, for a server adapter.
pub fn free_port() -> anyhow::Result<u16> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    Ok(listener.local_addr()?.port())
}
