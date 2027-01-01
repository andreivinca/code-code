//! Serving this machine's projects and chats to code-codes of other machines. Each
//! connection is a session: a frontend of this engine, like the window, that
//! shows the workspaces it attached to and sends them commands. What changes in
//! them is sent back as [`WorkspaceUpdate`](code_code_remote_protocol::WorkspaceUpdate)s, a few at a time; the lists of projects
//! and of machines, when the session watches them, as a whole; and how busy this machine
//! is, every half a minute, when it watches that. A session also
//! reaches the machines added here through tunnels: this machine connects to them,
//! and passes the messages on; and the agent-chat host here through chats.

mod attached;
mod chat;
mod listing;
pub(crate) mod load;
mod session;
mod tunnel;
mod window;

use std::cell::RefCell;
use std::io::{BufRead, BufReader, BufWriter};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;

use code_code_core::Ide;
use code_code_core::core_seat::{CoreAddress, CoreSeat};
use code_code_core::plugin::remote::AgentTools;
use code_code_core::runtime::{self, Model};
use code_code_remote_protocol as protocol;
use code_code_remote_protocol::endpoint::Endpoint;
use serde_json::Value;
use smol::channel::{Receiver, Sender, unbounded};

use crate::hosts::Hosts;

use session::Session;
#[cfg(test)]
pub(crate) use session::tests::{Threads, own_notebook};

/// The endpoint file of this code-code, which goes with it.
pub(crate) struct Published(Endpoint);

impl Drop for Published {
    fn drop(&mut self) {
        self.0.withdraw();
    }
}

/// Take connections from code-codes of other machines, straight from ssh or as the
/// relay hands them over; `hosts` says where code-code is on the machines added here. They
/// find this code-code for as long as what this returns is kept; the UIs of this machine
/// find it through `seat`. Fails when no port can be had, or where it is cannot be written.
pub(crate) fn serve(ide: &Model<Ide>, tools: Rc<dyn AgentTools>, hosts: &Hosts, seat: &CoreSeat) -> anyhow::Result<Published> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let endpoint = Endpoint::new(listener.local_addr()?.port());
    seat.publish(&CoreAddress { port: endpoint.port, token: endpoint.token.clone(), mcp_port: ide.read().mcp_port() })?;
    endpoint.publish()?;
    let (clients, accepted) = unbounded::<Client>();
    let token = endpoint.token.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (clients, token) = (clients.clone(), token.clone());
            std::thread::spawn(move || {
                if let Some(client) = Client::open(stream, &token) {
                    let _ = clients.send_blocking(client);
                }
            });
        }
    });
    let (ide, hosts) = (ide.downgrade(), hosts.clone());
    runtime::spawn(async move {
        while let Ok(client) = accepted.recv().await {
            let Some(model) = ide.upgrade() else {
                break;
            };
            let events = model.read().events().subscribe();
            let session = Rc::new(RefCell::new(Session::new(ide.clone(), client.out, tools.clone(), hosts.clone())));
            runtime::spawn(Session::run(session, client.incoming, events)).detach();
        }
    })
    .detach();
    Ok(Published(endpoint))
}

/// A session of `ide`, whose agents' tools are `tools`, at the end of channels, as a
/// client's connection would be: what goes to the first is what the client says, what
/// comes from the second what the session says.
#[cfg(test)]
pub(crate) fn session_in_process(ide: &Model<Ide>, tools: Rc<dyn AgentTools>) -> (Sender<Value>, Receiver<Value>) {
    let (to_session, incoming) = unbounded::<Value>();
    let (out, from_session) = unbounded::<Value>();
    let events = ide.read().events().subscribe();
    let session = Rc::new(RefCell::new(Session::new(ide.downgrade(), out, tools, Hosts::default())));
    runtime::spawn(Session::run(session, incoming, events)).detach();
    (to_session, from_session)
}

/// A client's connection, once it gave the token: its messages and the way back,
/// as they are on the wire.
struct Client {
    incoming: Receiver<Value>,
    out: Sender<Value>,
}

impl Client {
    /// Check the token the connection starts with, then pass its messages on in
    /// both directions on threads of their own.
    fn open(stream: TcpStream, token: &str) -> Option<Self> {
        let mut reader = BufReader::new(stream.try_clone().ok()?);
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        if line.trim() != token {
            return None;
        }
        let (to_engine, incoming) = unbounded::<Value>();
        std::thread::spawn(move || {
            while let Ok(Some(message)) = protocol::read(&mut reader) {
                if to_engine.send_blocking(message).is_err() {
                    break;
                }
            }
        });
        let (out, outgoing) = unbounded::<Value>();
        std::thread::spawn(move || {
            let mut writer = BufWriter::new(stream);
            protocol::write_all(&mut writer, &outgoing);
            let _ = writer.get_ref().shutdown(std::net::Shutdown::Both);
        });
        Some(Self { incoming, out })
    }
}
