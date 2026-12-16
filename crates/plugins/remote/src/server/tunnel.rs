//! A tunnel through this machine: its connection to a machine added here, which a
//! client talks through as if it had made the connection itself.

use code_code_core::runtime;
use code_code_remote_protocol as protocol;
use serde_json::Value;
use smol::channel::Sender;

use crate::connect::{Ending, Ssh};
use crate::transport::{Incoming, SshConnection, SshProcess, spawn_connection};

/// A tunnel a client opened to a machine added here.
pub(super) struct Tunnel {
    /// The `ssh` process carrying the connection to that machine, once it is made.
    _ssh: SshProcess,
    /// Where what the client says to that machine goes.
    out: Sender<Value>,
}

impl Tunnel {
    /// Connect to the code-code of `machine`, added here, running `program` there
    /// when none runs and saying the client's `hello`; what it says goes to `client`
    /// as what came through tunnel `id`, as this machine hears it.
    pub(super) fn open(id: u64, machine: &str, program: String, hello: Value, client: Sender<Value>) -> Self {
        let SshConnection { out, incoming, process } = spawn_connection(Ssh::new(machine, Vec::new()), program, hello, None);
        runtime::spawn(async move {
            while let Ok(incoming) = incoming.recv().await {
                match incoming {
                    Incoming::Message(message) => {
                        if client.try_send(protocol::tunnelled(id, message)).is_err() {
                            break;
                        }
                    }
                    Incoming::Ended(Ending { reason, program_missing }) => {
                        let _ = client.try_send(protocol::tunnel_ended(id, reason, program_missing));
                        break;
                    }
                }
            }
        })
        .detach();
        Self { _ssh: process, out }
    }

    /// Say `message`, the client's, to the machine at the other end.
    pub(super) fn say(&self, message: Value) {
        let _ = self.out.try_send(message);
    }
}
