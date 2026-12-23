//! A client's window attached to this engine: what is asked of it, and its answers.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use code_code_core::events::Question;
use code_code_core::ide::ProjectRef;
use code_code_core::plugin::remote::Window;
use code_code_core::runtime::{self, LocalFuture};
use code_code_remote_protocol::{self as protocol, ServerMessage, WindowCall};
use serde_json::Value;
use smol::channel::{Sender, bounded};

/// Where the answers to the calls not answered yet go, by call.
type Waiting = HashMap<u64, Sender<Result<Value, String>>>;

/// The window of a client of this machine, at the other end of its connection.
pub(super) struct ClientWindow {
    tools: Vec<String>,
    out: Sender<Value>,
    next_call: Cell<u64>,
    /// The calls it has to answer; `None` once the client is gone, which answers nothing more.
    waiting: RefCell<Option<Waiting>>,
}

impl ClientWindow {
    /// The window whose tools are `tools` of the client told things through `out`.
    pub(super) fn new(tools: Vec<String>, out: Sender<Value>) -> Self {
        Self { tools, out, next_call: Cell::new(1), waiting: RefCell::new(Some(Waiting::new())) }
    }

    /// The client answered call `call`.
    pub(super) fn answered(&self, call: u64, answer: Result<Value, String>) {
        let reply = self.waiting.borrow_mut().as_mut().and_then(|waiting| waiting.remove(&call));
        if let Some(reply) = reply {
            let _ = reply.try_send(answer);
        }
    }

    /// The client is gone: what waits for its answers fails.
    pub(super) fn close(&self) {
        self.waiting.borrow_mut().take();
    }

    /// Have the client's user answer `question`; declined when the client goes before it does.
    pub(super) fn ask(&self, question: Question) {
        let asking = self.ask_window(WindowCall::Ask { title: question.title.clone(), prompt: question.prompt.clone(), secret: question.secret });
        runtime::spawn(async move {
            let answer = asking.await.ok().and_then(|answer| answer.as_str().map(str::to_string));
            question.answer(answer);
        })
        .detach();
    }

    /// What the client's window answers to `asks`.
    fn ask_window(&self, asks: WindowCall) -> LocalFuture<anyhow::Result<Value>> {
        let (reply, answered) = bounded(1);
        let call = self.next_call.get();
        self.next_call.set(call + 1);
        let sent = protocol::encode(&ServerMessage::WindowCall { call, asks });
        if let (Ok(message), Some(waiting)) = (&sent, self.waiting.borrow_mut().as_mut()) {
            waiting.insert(call, reply);
            let _ = self.out.try_send(message.clone());
        }
        Box::pin(async move {
            sent?;
            match answered.recv().await {
                Ok(answer) => answer.map_err(anyhow::Error::msg),
                Err(_) => anyhow::bail!("The window closed"),
            }
        })
    }
}

impl Window for ClientWindow {
    fn tools(&self) -> Vec<String> {
        self.tools.clone()
    }

    fn call(&self, name: String, args: Value) -> LocalFuture<anyhow::Result<Value>> {
        self.ask_window(WindowCall::Tool { name, args })
    }

    fn show(&self, project: ProjectRef, thread: Option<String>) -> LocalFuture<anyhow::Result<()>> {
        let showing = self.ask_window(WindowCall::Show { project, thread });
        Box::pin(async move { showing.await.map(drop) })
    }

    fn open_file(&self, project: ProjectRef, args: Value) -> LocalFuture<anyhow::Result<Value>> {
        self.ask_window(WindowCall::OpenFile { project, args })
    }
}
