//! How a connection's messages travel to another machine's code-code: over an `ssh`
//! process of this machine ([`spawn_connection`]), which a [`Host`] and a server's
//! tunnel both start; or, for a `Host`, through a tunnel of the machine that added
//! the other one.

use std::cell::Cell;
use std::io::BufWriter;
use std::process::Child;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use code_code_remote_protocol as protocol;
use serde_json::Value;
use smol::channel::{Receiver, Sender, unbounded};

use crate::askpass::{Askpass, Passwords};
use crate::connect::{self, Connected, Ending, Ssh, last_line};
use crate::forward::Forwards;
use crate::host::Host;

/// What the reader of the connection hands the engine's thread.
pub(crate) enum Incoming {
    Message(Value),
    /// The connection ended; why.
    Ended(Ending),
}

/// A connection over `ssh` that is being made, or was.
pub(crate) struct SshConnection {
    /// Where what this side says to the other code-code goes.
    pub(crate) out: Sender<Value>,
    /// What the other code-code says, then why the connection ended.
    pub(crate) incoming: Receiver<Incoming>,
    /// The `ssh` process carrying it.
    pub(crate) process: SshProcess,
}

/// The `ssh` process carrying a connection, once it is made. It ends with this.
pub(crate) struct SshProcess {
    child: Arc<Mutex<Option<Child>>>,
}

impl Drop for SshProcess {
    fn drop(&mut self) {
        if let Some(child) = self.child.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
            connect::end(child);
        }
    }
}

/// How a connection's messages travel.
pub(crate) enum Transport {
    /// Over `ssh` from this machine.
    Ssh(SshLink),
    /// Through a tunnel of the machine that added this one, open for as long as the
    /// link lives.
    Tunnel(TunnelLink),
    /// Over channels to a session of this process, in tests.
    #[cfg(test)]
    InProcess,
}

/// A connection over `ssh` from this machine.
pub(crate) struct SshLink {
    /// How to run `ssh` to the machine.
    ssh_to: Ssh,
    /// The `ssh` process carrying the connection, once it is made.
    _ssh: SshProcess,
    /// The `ssh` processes that bring ports of the other machine here, by port.
    forwards: Forwards,
    /// Where the `ssh` processes to the machine ask for passwords, for as long as the
    /// host lives; without it they cannot.
    askpass: Option<Askpass>,
}

impl SshLink {
    pub(crate) fn new(ssh_to: Ssh, ssh: SshProcess, askpass: Option<Askpass>) -> Self {
        Self { ssh_to, _ssh: ssh, forwards: Forwards::default(), askpass }
    }

    /// Bring `port` of the machine here, unless it is here already.
    pub(crate) fn forward(&self, port: u16) -> std::io::Result<()> {
        self.forwards.open(&self.ssh_to, port)
    }

    /// Whether the user declined a question of ssh's, a password, so that ssh could not get in.
    pub(crate) fn declined(&self) -> bool {
        self.askpass.as_ref().is_some_and(Askpass::declined)
    }
}

/// A connection through a tunnel of the code-code of the machine that added this one.
pub(crate) struct TunnelLink {
    /// The connection to the machine that added this one.
    through: Rc<Host>,
    /// The tunnel's id there, once it opened.
    tunnel: Rc<Cell<Option<u64>>>,
    /// Whether the user declined a question `ssh` asked there.
    declined: Rc<Cell<bool>>,
}

impl TunnelLink {
    pub(crate) fn new(through: Rc<Host>, tunnel: Rc<Cell<Option<u64>>>, declined: Rc<Cell<bool>>) -> Self {
        Self { through, tunnel, declined }
    }

    /// Whether the user declined a question of the `ssh` there, a password, so that it
    /// could not get in.
    pub(crate) fn declined(&self) -> bool {
        self.declined.get()
    }
}

impl Drop for TunnelLink {
    fn drop(&mut self) {
        if let Some(tunnel) = self.tunnel.get() {
            self.through.close_tunnel(tunnel);
        }
    }
}

/// Connect to the machine on a thread of its own ([`connect::connect`]), then pass
/// messages through the connection's stdin and stdout. The `ssh` process goes in
/// the connection's `process` for its holder to end.
pub(crate) fn spawn_connection(ssh: Ssh, program: String, hello: Value, passwords: Option<Passwords>) -> SshConnection {
    let (out, outgoing) = unbounded::<Value>();
    let (to_engine, incoming) = unbounded::<Incoming>();
    let child = Arc::new(Mutex::new(None));
    let process = SshProcess { child: child.clone() };
    std::thread::spawn(move || {
        let authenticated = || {
            if let Some(passwords) = &passwords {
                passwords.accepted();
            }
        };
        let Connected { child: process, stdin, mut stdout, mut stderr, welcome } = match connect::connect(&ssh, &program, &hello, authenticated) {
            Ok(connected) => connected,
            Err(ending) => {
                if let Some(passwords) = &passwords {
                    passwords.refused();
                }
                let _ = to_engine.send_blocking(Incoming::Ended(ending));
                return;
            }
        };
        *child.lock().unwrap_or_else(PoisonError::into_inner) = Some(process);
        if to_engine.send_blocking(Incoming::Message(welcome)).is_err() {
            return;
        }
        std::thread::spawn(move || protocol::write_all(&mut BufWriter::new(stdin), &outgoing));
        let reason = loop {
            match protocol::read(&mut stdout) {
                Ok(Some(message)) => {
                    if to_engine.send_blocking(Incoming::Message(message)).is_err() {
                        return;
                    }
                }
                Ok(None) => break "the connection closed".to_string(),
                Err(error) => break error.to_string(),
            }
        };
        let said = connect::said(&mut stderr);
        let _ = to_engine.send_blocking(Incoming::Ended(Ending::because(last_line(&said).unwrap_or(reason))));
    });
    SshConnection { out, incoming, process }
}
