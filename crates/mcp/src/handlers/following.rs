//! What a call by the agent of a thread does to the threads it follows
//! ([`code_code_chat::follow`]): a message it sends has it told when that work is done, and
//! what it reads, waits for or stops itself it is not told again.

use code_code_chat::follow::{self, Attention};
use code_code_core::Ide;
use code_code_core::ide::Attended;
use code_code_core::runtime::Model;
use code_code_core::state::FollowedThread;
use serde_json::{Value, json};

use crate::caller::Origin;
use crate::{Tool, ToolArgs, ToolId};

/// The argument of `send_chat_message`, `run_tests` and `switch_branch` naming the thread whose agent calls. The server
/// gives it, no caller being told of it, and it goes with the call to the machine that runs
/// it: a thread started there for the message is one that agent started.
pub(super) const STARTED_BY: &str = "started_by_thread";

/// `args` of a call of `tool` saying which thread's agent sends a message, runs tests or
/// switches a branch.
pub(super) fn with_starter(tool: &ToolId, args: ToolArgs, origin: &Origin) -> ToolArgs {
    match &origin.thread {
        Some(thread) if matches!(tool, ToolId::Server(Tool::SendChatMessage | Tool::RunTests | Tool::SwitchBranch)) => args.with_text(STARTED_BY, thread.clone()),
        _ => args,
    }
}

/// What a call does to the threads its caller follows.
pub(super) struct Following {
    /// The thread whose agent calls; `None` for a caller of no thread, which follows none.
    by: Option<String>,
    /// The machine the call runs on; `None` for this one.
    machine: Option<String>,
    effect: Effect,
}

/// How a call that succeeded changes what its caller follows.
enum Effect {
    None,
    /// It sent a message; `wakes` when the caller is to be told what comes of it.
    Sent { wakes: bool },
    /// It read how a thread stands, waiting for it when it is attended.
    Read { _attention: Option<Attention> },
    /// It stopped or closed a thread.
    Stopped,
}

impl Following {
    /// What a call of `tool` with `args` from `origin`, running on `machine`, does; `sender`
    /// is the thread that started the caller's own.
    pub(super) fn of(ide: &Model<Ide>, tool: &ToolId, args: &ToolArgs, origin: &Origin, sender: Option<&str>, machine: Option<String>) -> anyhow::Result<Self> {
        let effect = match tool {
            ToolId::Server(Tool::SendChatMessage) => {
                let answers_its_sender = machine.is_none() && sender.is_some() && args.text("thread") == sender;
                Effect::Sent { wakes: args.boolean("wake_when_done", !answers_its_sender)? }
            }
            ToolId::Server(Tool::GetChatThread) => {
                let waited = args.text("thread").filter(|_| args.value("wait") == Some(&Value::Bool(true)));
                let attended = origin.thread.clone().zip(waited).map(|(by, thread)| Attended { by, machine: machine.clone(), thread: thread.to_string() });
                Effect::Read { _attention: attended.map(|attended| Attention::new(ide, attended)) }
            }
            ToolId::Server(Tool::StopChat | Tool::CloseChatThread) => Effect::Stopped,
            _ => Effect::None,
        };
        Ok(Self { by: origin.thread.clone(), machine, effect })
    }

    /// Do it, the call having answered `result`.
    pub(super) fn after(self, ide: &Model<Ide>, result: &mut Value) {
        let after_turn = match (&self.effect, result.as_object_mut()) {
            (Effect::Sent { .. }, Some(answer)) => answer.remove("after_turn"),
            _ => None,
        };
        let (Some(by), Some(thread)) = (self.by, result["thread_id"].as_str().map(str::to_string)) else {
            return;
        };
        match self.effect {
            Effect::Sent { wakes } => {
                let wakes = wakes && thread != by;
                if wakes {
                    let started = result["started"].as_bool().unwrap_or_default();
                    let after_turn = after_turn.and_then(|turn| turn.as_str().map(str::to_string));
                    follow::follow(ide, FollowedThread { by, machine: self.machine, thread, started, after_turn, told: Vec::new() });
                }
                result["wakes_you"] = json!(wakes);
            }
            Effect::Read { .. } => follow::heard(ide, &by, self.machine.as_deref(), result),
            Effect::Stopped if result["closed"] != json!(false) => drop(ide.update(|ide| ide.unfollow_thread(&by, self.machine.as_deref(), &thread))),
            Effect::Stopped | Effect::None => {}
        }
    }
}
