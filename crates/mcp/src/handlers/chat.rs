//! The project's chat with coding agents: its threads, sending them messages, how
//! they stand, stopping them, and the rest the Chat panel does: what a thread runs
//! with, answering its agent, its queue, trying a turn again, the agent's reports. The agents run in agent-chat's host on the machine the
//! project is on: a call for a remote project runs there, so these reach this
//! machine's host.

use code_code_chat::control::{self, QueueAction, Settings};
use code_code_chat::threads::{self, DEFAULT_AGENT, Message, Thread};
use code_code_core::Ide;
use code_code_core::chat::open_here;
use code_code_core::runtime::Model;
use loft_protocol::{AgentInfoKind, DecisionKind, HarnessId, PermissionMode, QuestionAnswer, ReadDetail, RequestReply};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::target::Target;
use super::timeout;
use crate::ToolArgs;

pub(super) async fn list_chat_threads(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let dir = chat_dir(ide, args)?;
    let (elsewhere, active) = {
        let ide = ide.read();
        (ide.chat_threads_elsewhere(None, &dir), ide.active_chat_threads(None, &dir))
    };
    let mut listed = threads::list(open_here()?, dir, elsewhere).await?;
    for row in listed.as_array_mut().into_iter().flatten() {
        let id = row["thread_id"].as_str().unwrap_or_default();
        row["active"] = Value::Bool(active.iter().any(|thread| thread.thread == id));
    }
    Ok(listed)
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
    let attachments = strings(args, "attachments")?.iter().map(|path| control::attachment(&dir, path)).collect::<anyhow::Result<_>>()?;
    let message = Message { text, attachments, steer: args.boolean("steer", false)? };
    let settings = Settings { agent: None, ..settings(args)? };
    let Some(folder) = args.string("folder")?.map(str::to_string) else {
        return threads::send(open_here()?, dir, thread, message, settings).await;
    };
    anyhow::ensure!(matches!(thread, Thread::New { .. }), "`folder` is for a new thread: give new_thread=true and no thread");
    let sent = threads::send(open_here()?, folder, thread, message, settings).await?;
    let started = sent["thread_id"].as_str().ok_or_else(|| anyhow::anyhow!("The chat's host gave no thread_id"))?.to_string();
    ide.update(|ide| ide.add_chat_thread_elsewhere(None, &dir, started));
    Ok(sent)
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

pub(super) async fn set_chat_thread(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let dir = chat_dir(ide, args)?;
    let thread = args.string("thread")?.map(str::to_string);
    let settings = Settings { agent: args.text("agent").map(|agent| HarnessId(agent.to_string())), ..settings(args)? };
    let title = args.text("title").map(str::to_string);
    let resume_at_reset = args.value("resume_at_reset").map(|_| args.required_boolean("resume_at_reset")).transpose()?;
    control::configure(open_here()?, dir, thread, settings, title, resume_at_reset).await
}

pub(super) async fn list_chat_models(args: &ToolArgs) -> anyhow::Result<Value> {
    let agent = args.string("agent")?.unwrap_or(DEFAULT_AGENT).to_string();
    control::models(open_here()?, agent).await
}

pub(super) async fn answer_chat_request(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let dir = chat_dir(ide, args)?;
    let thread = args.string("thread")?.map(str::to_string);
    let request = args.required_text("request_id")?.to_string();
    let decision: DecisionKind = named(args.required_text("decision")?, "decision")?;
    let answers = match args.value("answers") {
        Some(answers) => question_answers(answers)?,
        None => Vec::new(),
    };
    let message = args.text("message").map(str::to_string);
    let reply = (!answers.is_empty() || message.is_some()).then_some(RequestReply { answers, message });
    control::respond(open_here()?, dir, thread, request, decision, reply).await
}

pub(super) async fn manage_chat_queue(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let dir = chat_dir(ide, args)?;
    let thread = args.string("thread")?.map(str::to_string);
    let id = args.number("id").ok_or_else(|| anyhow::anyhow!("`id` is required: a queued message's id, as get_chat_thread lists them"))?;
    let action = match args.required_text("action")? {
        "remove" => QueueAction::Remove { id },
        "move" => QueueAction::Move { id, to: args.number("to").ok_or_else(|| anyhow::anyhow!("`to` is required to move: the queued message to take the place of"))? },
        "send_now" => QueueAction::SendNow { id },
        other => anyhow::bail!("action is remove, move or send_now, not {other}"),
    };
    control::queue(open_here()?, dir, thread, action).await
}

pub(super) async fn retry_chat_turn(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let dir = chat_dir(ide, args)?;
    let thread = args.string("thread")?.map(str::to_string);
    let turn = args.text("turn").map(str::to_string);
    control::retry(open_here()?, dir, thread, turn).await
}

pub(super) async fn get_chat_agent_info(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let dir = chat_dir(ide, args)?;
    let thread = args.string("thread")?.map(str::to_string);
    let kind: AgentInfoKind = named(args.text("kind").unwrap_or("context"), "kind")?;
    control::agent_info(open_here()?, dir, thread, kind).await
}

/// The model, effort and permission mode a call sets: "default" goes back to the
/// default, and what it does not give stays.
fn settings(args: &ToolArgs) -> anyhow::Result<Settings> {
    let choice = |key: &str| args.text(key).map(|value| (value != "default").then(|| value.to_string()));
    let permission_mode = match args.text("permission_mode") {
        Some("default") => Some(None),
        Some(mode) => Some(Some(named::<PermissionMode>(mode, "permission_mode")?)),
        None => None,
    };
    Ok(Settings { agent: None, model: choice("model"), effort: choice("effort"), permission_mode })
}

/// The value of `T` named `name`, as the protocol spells it; `key` says which
/// argument it was.
fn named<T: DeserializeOwned>(name: &str, key: &str) -> anyhow::Result<T> {
    serde_json::from_value(json!(name)).map_err(|_| anyhow::anyhow!("`{key}` cannot be {name}"))
}

/// The strings of the array argument `key`; none when it is not given.
fn strings(args: &ToolArgs, key: &str) -> anyhow::Result<Vec<String>> {
    let Some(value) = args.value(key) else {
        return Ok(Vec::new());
    };
    let items = value.as_array().ok_or_else(|| anyhow::anyhow!("`{key}` must be an array of strings"))?;
    items.iter().map(|item| item.as_str().map(str::to_string).ok_or_else(|| anyhow::anyhow!("`{key}` must be an array of strings"))).collect()
}

/// The answers to a question, from `{ question id: answer or [answers] }`.
fn question_answers(answers: &Value) -> anyhow::Result<Vec<QuestionAnswer>> {
    let answers = answers.as_object().ok_or_else(|| anyhow::anyhow!("`answers` must be an object: question id to answer"))?;
    answers
        .iter()
        .map(|(id, answer)| {
            let picked = match answer {
                Value::String(text) => vec![text.clone()],
                Value::Array(items) => items.iter().filter_map(Value::as_str).map(str::to_string).collect(),
                _ => anyhow::bail!("The answer to {id} must be a string or an array of strings"),
            };
            Ok(QuestionAnswer { id: id.clone(), answers: picked })
        })
        .collect()
}
