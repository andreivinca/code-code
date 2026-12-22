//! A tunnel through this machine: its connection to a machine added here, which a
//! client talks through as if it had made the connection itself.

use std::cell::RefCell;
use std::rc::Rc;

use code_code_core::events::Question;
use code_code_core::runtime;
use code_code_remote_protocol as protocol;
use serde_json::Value;
use smol::channel::Sender;

use crate::askpass::{Askpass, KnownPasswords};
use crate::connect::{Ending, Ssh};
use crate::transport::{Incoming, SshConnection, SshProcess, spawn_connection};

/// A tunnel a client opened to a machine added here.
pub(super) struct Tunnel {
    /// The `ssh` process carrying the connection to that machine, once it is made.
    _ssh: SshProcess,
    /// Where what the client says to that machine goes.
    out: Sender<Value>,
    /// Where that `ssh` asks for passwords, for as long as the tunnel lives; without it
    /// it cannot.
    _askpass: Option<Askpass>,
    /// What `ssh` asks the client's user, until they answer.
    asked: Rc<RefCell<Option<Question>>>,
}

impl Tunnel {
    /// Connect to the code-code of `machine`, added here, running `program` there
    /// when none runs and saying the client's `hello`; what it says goes to `client`
    /// as what came through tunnel `id`, as this machine hears it. What `known` does not
    /// answer of what `ssh` asks goes to the client's user, when the client `can_answer`.
    pub(super) fn open(id: u64, machine: &str, program: String, hello: Value, known: KnownPasswords, can_answer: bool, client: Sender<Value>) -> Self {
        let asked = Rc::new(RefCell::new(None));
        let put = {
            let (asked, client) = (Rc::downgrade(&asked), client.clone());
            move |question: Question| match asked.upgrade() {
                Some(asked) if can_answer => {
                    let asks = protocol::tunnel_asks(id, question.prompt.clone(), question.secret);
                    *asked.borrow_mut() = Some(question);
                    let _ = client.try_send(asks);
                }
                _ => question.answer(None),
            }
        };
        let askpass = Askpass::start(machine, known, put).inspect_err(|error| eprintln!("ssh to {machine} cannot ask for passwords: {error}")).ok();
        let ssh_to = Ssh::new(machine, askpass.as_ref().map(Askpass::env).unwrap_or_default());
        let SshConnection { out, incoming, process } = spawn_connection(ssh_to, program, hello, askpass.as_ref().map(Askpass::passwords));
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
        Self { _ssh: process, out, _askpass: askpass, asked }
    }

    /// Say `message`, the client's, to the machine at the other end.
    pub(super) fn say(&self, message: Value) {
        let _ = self.out.try_send(message);
    }

    /// The client's user answered what `ssh` asked last; `None` declines it.
    pub(super) fn answer(&self, answer: Option<String>) {
        if let Some(question) = self.asked.borrow_mut().take() {
            question.answer(answer);
        }
    }
}
