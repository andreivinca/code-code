//! The project's chat with coding agents: its threads, sending them messages, how
//! they stand, stopping them. The agents run in agent-chat's host on the machine the
//! project is on: a call for a remote project runs there, so these reach this
//! machine's host.

use code_code_chat::threads::{self, DEFAULT_AGENT, Thread};
use code_code_core::Ide;
use code_code_core::chat::open_here;
use code_code_core::runtime::Model;
use loft_protocol::ReadDetail;
use serde_json::Value;

use super::target::Target;
use super::timeout;
use crate::ToolArgs;

pub(super) async fn list_chat_threads(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let dir = chat_dir(ide, args)?;
    threads::list(open_here()?, dir).await
}

pub(super) async fn send_chat_message(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let dir = chat_dir(ide, args)?;
    let text = args.required_text("text")?.to_string();
    let agent = args.string("agent")?.unwrap_or(DEFAULT_AGENT).to_string();
    let thread = match (args.string("thread")?, args.boolean("new_thread", false)?) {
        (Some(id), _) => Thread::Id(id.to_string()),
        (None, true) => Thread::New { agent },
        (None, false) => Thread::Latest { agent },
    };
    threads::send(open_here()?, dir, thread, text).await
}

pub(super) async fn get_chat_thread(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let dir = chat_dir(ide, args)?;
    let thread = args.string("thread")?.map(str::to_string);
    let transcript = match args.string("transcript")?.unwrap_or("none") {
        "none" => None,
        "summary" => Some(ReadDetail::Summary),
        "full" => Some(ReadDetail::Full),
        other => anyhow::bail!("transcript is none, summary or full, not {other}"),
    };
    if args.boolean("wait", false)? {
        threads::wait(open_here()?, dir.clone(), thread.clone(), timeout(args, 600)).await?;
    }
    threads::read(open_here()?, dir, thread, transcript).await
}

pub(super) async fn stop_chat(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let dir = chat_dir(ide, args)?;
    let thread = args.string("thread")?.map(str::to_string);
    threads::stop(open_here()?, dir, thread).await
}

/// The folder of the project the call names, where its chat's agents work; the home
/// folder for the Lead.
fn chat_dir(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<String> {
    let ide = ide.read();
    match Target::named(&ide, args)? {
        Target::Lead => Ok(ide.lead_dir(None)?.to_string_lossy().into_owned()),
        Target::Project(ix) => Ok(ide.projects()[ix].dir().to_string_lossy().into_owned()),
    }
}
