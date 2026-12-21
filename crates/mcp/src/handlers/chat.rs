//! The project's chat with coding agents: its threads, sending them messages, how
//! they stand, stopping them, and the rest the Chat panel does: what a thread runs
//! with, answering its agent, its queue, trying a turn again, the agent's reports. The agents run in agent-chat's host on the machine the
//! project is on: a call for a remote project runs there, so these reach this
//! machine's host.

use code_code_chat::bindings::{owner_and_choices, prepare};
use code_code_chat::branches::switch_thread_branch;
use code_code_chat::control::{self, QueueAction, Settings, WorkIn};
use code_code_chat::threads::{self, Chat, DEFAULT_AGENT, Message, NewThread, Thread};
use code_code_core::Ide;
use code_code_core::chat::open_here;
use code_code_core::kept_chats::ChatOwner;
use code_code_core::plugin::view::FormValues;
use code_code_core::plugin::{Requester, thread_workspace};
use code_code_core::runtime::Model;
use loft_protocol::{AgentInfoKind, DecisionKind, HarnessId, PermissionMode, QuestionAnswer, ReadDetail, RequestReply};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::target::Target;
use super::timeout;
use crate::ToolArgs;

pub(super) async fn list_chat_threads(ide: &Model<Ide>, target: &Target) -> anyhow::Result<Value> {
    let chat = chat_of(ide, target)?;
    let owner = chat.owner.as_ref().map_or(ChatOwner::Lead, |owner| ChatOwner::Project(owner.into()));
    let active = ide.read().active_chat_threads(None, &chat.dir, &owner);
    let mut listed = threads::list(open_here()?, chat).await?;
    for row in listed.as_array_mut().into_iter().flatten() {
        let id = row["thread_id"].as_str().unwrap_or_default();
        if row["active"].is_null() {
            row["active"] = Value::Bool(active.iter().any(|thread| thread.thread == id));
        }
    }
    Ok(listed)
}

pub(super) async fn send_chat_message(ide: &Model<Ide>, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let chat = chat_of(ide, target)?;
    let text = args.required_text("text")?.to_string();
    let agent = args.string("agent")?.unwrap_or(DEFAULT_AGENT).to_string();
    let existing = args.string("thread")?.map(str::to_string);
    let new_thread = args.boolean("new_thread", false)?;
    let folder = args.string("folder")?.map(str::to_string);
    let workspace = args.text("workspace").map(str::to_string);
    if workspace.is_some() || args.value("workspace_options").is_some() {
        anyhow::ensure!(new_thread && existing.is_none() && folder.is_none(), "`workspace` is for a new thread of a project: give new_thread=true, and neither thread nor folder");
    }
    let attachments = strings(args, "attachments")?.iter().map(|path| control::attachment(&chat.dir, path)).collect::<anyhow::Result<_>>()?;
    let message = Message { text, attachments, steer: args.boolean("steer", false)? };
    let settings = Settings { agent: None, ..settings(args)? };
    if let Some(folder) = folder {
        anyhow::ensure!(new_thread && existing.is_none(), "`folder` is for a new thread: give new_thread=true and no thread");
        let new = match target {
            Target::Lead => NewThread::Lead,
            _ => NewThread::InFolder,
        };
        let thread = Thread::New { agent, new };
        let sent = threads::send(open_here()?, Chat { dir: folder, owner: None, elsewhere: Vec::new() }, thread, message, settings).await?;
        let started = sent["thread_id"].as_str().ok_or_else(|| anyhow::anyhow!("The chat's host gave no thread_id"))?.to_string();
        ide.update(|ide| ide.add_chat_thread_elsewhere(None, &chat.dir, started));
        return Ok(sent);
    }
    let thread = match existing {
        Some(id) => Thread::Id(id),
        None => {
            let new = new_thread_of(ide, target, args, workspace.as_deref()).await?;
            if new_thread {
                Thread::New { agent, new }
            } else {
                Thread::Latest { agent, new }
            }
        }
    };
    threads::send(open_here()?, chat, thread, message, settings).await
}

/// How a new thread of the chat a call names is made: the Lead's; a project's, in the
/// workspace `workspace` names among those its plugin offers, else in the one it gives an
/// agent's thread (a Git project's original checkout), set up with `workspace_options`.
async fn new_thread_of(ide: &Model<Ide>, target: &Target, args: &ToolArgs, workspace: Option<&str>) -> anyhow::Result<NewThread> {
    if let Target::Lead = target {
        anyhow::ensure!(workspace.is_none(), "The Lead's threads work in its folder: `workspace` is for a project's thread");
        return Ok(NewThread::Lead);
    }
    let ix = target.index(&ide.read())?;
    let preparing = prepare(ide, ix, Requester::Agent, workspace.map(str::to_string), workspace_options(args)?)?;
    Ok(NewThread::Project(Box::new(preparing.await?)))
}

/// The workspaces a project's plugin offers its threads, which `workspace` names: each
/// one's id, what it is, what its thread shares with others, the settings it asks for,
/// why it cannot be chosen now; the one a person's new thread starts with, and the one
/// an agent's does.
pub(super) async fn list_thread_workspaces(ide: &Model<Ide>, target: &Target) -> anyhow::Result<Value> {
    anyhow::ensure!(!matches!(target, Target::Lead), "The Lead's threads work in its folder; name a project");
    let ix = target.index(&ide.read())?;
    let (owner, listing) = owner_and_choices(&ide.read(), ix)?;
    let choices = listing.await?;
    Ok(json!({
        "project": owner.path,
        "workspaces": choices.choices,
        "default": choices.default,
        "agent_default": choices.agent_default.as_ref().unwrap_or(&choices.default),
    }))
}

/// The settings `workspace_options` gives a new thread's workspace: field id to value.
fn workspace_options(args: &ToolArgs) -> anyhow::Result<FormValues> {
    let Some(options) = args.value("workspace_options") else {
        return Ok(FormValues::new());
    };
    let options = options.as_object().ok_or_else(|| anyhow::anyhow!("`workspace_options` must be an object: field id to value"))?;
    options
        .iter()
        .map(|(field, value)| {
            let value = value.as_str().ok_or_else(|| anyhow::anyhow!("The value of {field} must be a string"))?;
            Ok((field.clone(), value.to_string()))
        })
        .collect()
}

pub(super) async fn get_chat_thread(ide: &Model<Ide>, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let chat = chat_of(ide, target)?;
    let thread = args.string("thread")?.map(str::to_string);
    let transcript = match args.string("transcript")?.unwrap_or("none") {
        "none" => None,
        "summary" => Some(ReadDetail::Summary),
        "full" => Some(ReadDetail::Full),
        other => anyhow::bail!("transcript is none, summary or full, not {other}"),
    };
    if args.boolean("wait", false)? {
        threads::wait(open_here()?, chat.clone(), thread.clone(), timeout(args, 600)).await?;
    }
    threads::read(open_here()?, chat, thread, transcript).await
}

pub(super) async fn stop_chat(ide: &Model<Ide>, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let chat = chat_of(ide, target)?;
    let thread = args.string("thread")?.map(str::to_string);
    threads::stop(open_here()?, chat, thread).await
}

/// The chat of the project the call names: in the project's folder, where its agents
/// work, listing that project's threads; the Lead's, in the home folder. Its threads
/// include those it started in other folders.
fn chat_of(ide: &Model<Ide>, target: &Target) -> anyhow::Result<Chat> {
    let ide = ide.read();
    let (dir, owner) = match target {
        Target::Lead => (ide.lead_dir(None)?.to_string_lossy().into_owned(), None),
        Target::Owner(_) | Target::Workspace(_) => {
            let project = &ide.projects()[target.index(&ide)?];
            (project.dir().to_string_lossy().into_owned(), Some(project.path().to_string_lossy().into_owned()))
        }
    };
    let elsewhere = ide.chat_threads_elsewhere(None, &dir);
    Ok(Chat { dir, owner, elsewhere })
}

/// A remote branch switch is always addressed to the checked binding, never to the latest thread.
pub(super) async fn switch_bound_branch(ide: &Model<Ide>, binding: code_code_core::ide::ThreadBinding, args: ToolArgs) -> anyhow::Result<Value> {
    let branch = args.required_text("branch")?.to_owned();
    switch_thread_branch(ide, open_here()?, loft_protocol::ThreadId(binding.thread), binding.revision, Some(branch)).await?;
    Ok(Value::Null)
}

pub(super) async fn set_chat_thread(ide: &Model<Ide>, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let chat = chat_of(ide, target)?;
    let thread = args.string("thread")?.map(str::to_string);
    let settings = Settings { agent: args.text("agent").map(|agent| HarnessId(agent.to_string())), ..settings(args)? };
    let title = args.text("title").map(str::to_string);
    let resume_at_reset = args.value("resume_at_reset").map(|_| args.required_boolean("resume_at_reset")).transpose()?;
    let worktree_path = args.text("worktree_path").map(str::to_string);
    let mut branch = args.text("branch").map(str::to_string);
    let work_in = match (args.text("workspace"), worktree_path) {
        (None, None) => None,
        (Some(thread_workspace::LOCAL), None) => Some(WorkIn::Local),
        (Some(thread_workspace::WORKTREE), None) => Some(WorkIn::NewWorktree { branch: branch.take() }),
        (Some(thread_workspace::WORKTREE), Some(path)) => Some(WorkIn::Existing { path }),
        (_, Some(_)) => anyhow::bail!("worktree_path goes with workspace={}", thread_workspace::WORKTREE),
        (Some(other), None) => anyhow::bail!("workspace is {} or {}, not {other}", thread_workspace::LOCAL, thread_workspace::WORKTREE),
    };
    anyhow::ensure!(work_in.is_none() || branch.is_none(), "Choose the destination first, then switch its branch in a separate call");
    let (thread, revision) = control::configure(open_here()?, chat, thread, settings, title, resume_at_reset, work_in).await?;
    if let Some(branch) = branch {
        switch_thread_branch(ide, open_here()?, thread.clone(), revision, Some(branch)).await?;
    }
    Ok(json!({ "thread_id": thread }))
}

pub(super) async fn list_chat_models(args: &ToolArgs) -> anyhow::Result<Value> {
    let agent = args.string("agent")?.unwrap_or(DEFAULT_AGENT).to_string();
    control::models(open_here()?, agent).await
}

pub(super) async fn answer_chat_request(ide: &Model<Ide>, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let chat = chat_of(ide, target)?;
    let thread = args.string("thread")?.map(str::to_string);
    let request = args.required_text("request_id")?.to_string();
    let decision: DecisionKind = named(args.required_text("decision")?, "decision")?;
    let answers = match args.value("answers") {
        Some(answers) => question_answers(answers)?,
        None => Vec::new(),
    };
    let message = args.text("message").map(str::to_string);
    let reply = (!answers.is_empty() || message.is_some()).then_some(RequestReply { answers, message });
    control::respond(open_here()?, chat, thread, request, decision, reply).await
}

pub(super) async fn manage_chat_queue(ide: &Model<Ide>, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let chat = chat_of(ide, target)?;
    let thread = args.string("thread")?.map(str::to_string);
    let id = args.number("id").ok_or_else(|| anyhow::anyhow!("`id` is required: a queued message's id, as get_chat_thread lists them"))?;
    let action = match args.required_text("action")? {
        "remove" => QueueAction::Remove { id },
        "move" => QueueAction::Move { id, to: args.number("to").ok_or_else(|| anyhow::anyhow!("`to` is required to move: the queued message to take the place of"))? },
        "send_now" => QueueAction::SendNow { id },
        other => anyhow::bail!("action is remove, move or send_now, not {other}"),
    };
    control::queue(open_here()?, chat, thread, action).await
}

pub(super) async fn retry_chat_turn(ide: &Model<Ide>, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let chat = chat_of(ide, target)?;
    let thread = args.string("thread")?.map(str::to_string);
    let turn = args.text("turn").map(str::to_string);
    control::retry(open_here()?, chat, thread, turn).await
}

pub(super) async fn get_chat_agent_info(ide: &Model<Ide>, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let chat = chat_of(ide, target)?;
    let thread = args.string("thread")?.map(str::to_string);
    let kind: AgentInfoKind = named(args.text("kind").unwrap_or("context"), "kind")?;
    control::agent_info(open_here()?, chat, thread, kind).await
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

#[cfg(test)]
mod tests {
    use code_code_chat::bindings::{self, PersonThread, Proposal};
    use code_code_chat::threads::NewThread;
    use code_code_core::Ide;
    use code_code_core::plugin::fixture::{self, NotebookPlugin};
    use code_code_core::plugin::view::FormValues;
    use code_code_core::plugin::{Plugins, Provisioning};
    use code_code_core::runtime::{self, Model};
    use serde_json::{Value, json};

    use super::super::target::{Asker, Route, Target};
    use super::{new_thread_of, send_chat_message};
    use crate::{Tool, ToolArgs, ToolId};

    /// A folder of its own for one test, removed when the test ends.
    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
            let dir = std::env::temp_dir().join(format!("code-code-chat-workspaces-{name}-{}-{nonce}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// What a call of `tool` with `args` from a client of no thread acts on.
    fn target_of(ide: &Model<Ide>, tool: Tool, args: &ToolArgs) -> anyhow::Result<Target> {
        let Route::Here(target) = runtime::block_on(Route::of(ide, &ToolId::Server(tool), args, Asker::Free { home: None }))? else {
            anyhow::bail!("{} runs elsewhere", tool.name());
        };
        Ok(target)
    }

    /// The choice and settings of a new thread `args` would make.
    fn made(ide: &Model<Ide>, args: Value) -> anyhow::Result<(String, Provisioning, Option<String>)> {
        let workspace = args["workspace"].as_str().map(str::to_string);
        let args = ToolArgs::new(args);
        let target = target_of(ide, Tool::SendChatMessage, &args)?;
        match runtime::block_on(new_thread_of(ide, &target, &args, workspace.as_deref()))? {
            NewThread::Project(prepared) => Ok((prepared.choice, prepared.provisioning, prepared.configured.label)),
            NewThread::Lead => Ok(("@lead".into(), Provisioning::ReuseOriginal, None)),
            NewThread::InFolder => anyhow::bail!("made in a folder"),
        }
    }

    #[test]
    fn an_agents_new_thread_of_a_git_project_works_in_its_checkout_unless_it_asks_for_a_worktree() {
        let scratch = Scratch::new("git");
        let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&scratch.0).args(["-c", "user.name=me", "-c", "user.email=me@here"]).args(args).status().unwrap().success());
        git(&["init", "-q", "-b", "develop"]);
        git(&["commit", "-q", "--allow-empty", "-m", "first"]);
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        ide.update(|ide| ide.open_project(scratch.0.clone())).unwrap();

        assert_eq!(made(&ide, json!({})).unwrap().1, Provisioning::ReuseOriginal);
        assert_eq!(made(&ide, json!({ "workspace": "local" })).unwrap().0, "local");
        assert_eq!(made(&ide, json!({ "workspace": "worktree" })).unwrap().1, Provisioning::MappedCheckout);
        assert!(made(&ide, json!({ "workspace": "teleport" })).is_err());
        assert_eq!(made(&ide, json!({ "project": "@lead" })).unwrap().0, "@lead");
        assert!(made(&ide, json!({ "project": "@lead", "workspace": "local" })).is_err());

        let send = |args: Value| {
            let args = ToolArgs::new(args);
            runtime::block_on(send_chat_message(&ide, &target_of(&ide, Tool::SendChatMessage, &args)?, &args))
        };
        for refused in [
            json!({ "text": "go", "workspace": "worktree" }),
            json!({ "text": "go", "new_thread": true, "thread": "t1", "workspace": "worktree" }),
            json!({ "text": "go", "new_thread": true, "folder": "/tmp", "workspace": "local" }),
        ] {
            let error = send(refused.clone()).unwrap_err();
            assert!(format!("{error:#}").contains("`workspace` is for a new thread"), "{refused}: {error:#}");
        }
    }

    #[test]
    fn a_pending_proposal_follows_a_reordered_project_but_not_a_reopened_one() {
        let first = Scratch::new("proposal-first");
        let second = Scratch::new("proposal-second");
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let ix = ide.update(|ide| ide.open_project(first.0.clone())).unwrap().index;
        let other = ide.update(|ide| ide.open_project(second.0.clone())).unwrap().index;
        let owner = ide.read().projects()[ix].chat_project();
        let pending = bindings::person_thread(&ide, ix).unwrap();
        ide.update(|ide| ide.move_project(ix, other));
        let Proposal::Made(made) = runtime::block_on(pending).unwrap() else {
            panic!("a folder should use the default workspace");
        };
        assert_eq!(made.binding.project_path, owner.path.to_string_lossy());

        let ix = ide.read().owner_index(&owner).unwrap();
        let pending = bindings::person_thread(&ide, ix).unwrap();
        ide.update(|ide| ide.close_local_project(ix, true)).unwrap();
        ide.update(|ide| ide.open_project(first.0.clone())).unwrap();
        assert!(runtime::block_on(pending).is_err());
    }

    #[test]
    fn a_persons_new_thread_of_a_git_project_works_in_it_pinned_and_unpinned_without_a_branch() {
        let scratch = Scratch::new("person");
        let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&scratch.0).args(["-c", "user.name=me", "-c", "user.email=me@here"]).args(args).status().unwrap().success());
        git(&["init", "-q", "-b", "develop"]);
        git(&["commit", "-q", "--allow-empty", "-m", "first"]);
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let ix = ide.update(|ide| ide.open_project(scratch.0.clone())).unwrap().index;
        let proposed = || match runtime::block_on(bindings::person_thread(&ide, ix).unwrap()).unwrap() {
            Proposal::Made(made) => made,
            Proposal::Asks(choices) => panic!("a Git project's + asked among {choices:?}"),
        };

        let made = proposed();
        assert_eq!((made.binding.choice.as_str(), made.binding.provisioning.as_str(), made.pinned), ("local", loft_protocol::REUSE_ORIGINAL, true));
        assert!(made.binding.request_id.is_empty());

        git(&["checkout", "-q", "--detach"]);
        let made = proposed();
        assert_eq!((made.binding.choice.as_str(), made.pinned), ("local", false));
    }

    /// A person's + of a project whose plugin offers workspaces of its own asks which;
    /// the one chosen is checked and set up as its plugin says, its required settings
    /// first, never another one in its place.
    #[test]
    fn a_persons_new_thread_of_a_plugins_project_is_chosen_and_set_up_as_asked() {
        let scratch = Scratch::new("person-notebook");
        std::fs::write(scratch.0.join(fixture::MARKER), "").unwrap();
        let ide = Ide::in_memory(Plugins::new(vec![Box::new(NotebookPlugin)], Vec::new()));
        let ix = ide.update(|ide| ide.open_project(scratch.0.clone())).unwrap().index;

        let Proposal::Asks(choices) = runtime::block_on(bindings::person_thread(&ide, ix).unwrap()).unwrap() else {
            panic!("a plugin with settings started a thread without asking");
        };
        assert_eq!(choices.chooser().unwrap().fields[0].value, fixture::SCRATCH);
        let configure = |choice: &str, values: FormValues| runtime::block_on(bindings::configure_thread(&ide, ix, choice.into(), values).unwrap());
        let missing = configure(fixture::SANDBOX, FormValues::new()).unwrap_err();
        assert!(format!("{missing:#}").contains("Label is required"), "{missing:#}");
        assert!(configure("worktree", FormValues::new()).is_err());
        let values = FormValues::from([(fixture::LABEL_FIELD.to_string(), "mine".to_string()), (fixture::KEY_FIELD.to_string(), "s3cret".to_string())]);
        let prepared = configure(fixture::SANDBOX, values).unwrap();
        assert_eq!((prepared.choice.as_str(), prepared.provisioning, prepared.pinned), (fixture::SANDBOX, Provisioning::NewInstance, false));
        let made = PersonThread::of(&prepared);
        for snapshot in [serde_json::to_string(&prepared).unwrap(), serde_json::to_string(&made).unwrap()] {
            assert!(!snapshot.contains("s3cret"), "a password went into {snapshot}");
        }
        assert_eq!((made.binding.label.as_deref(), made.binding.settings.map(|settings| settings.value)), (Some("mine"), Some("mine".to_string())));
    }

    #[test]
    fn a_plugins_own_workspaces_are_chosen_and_set_up_as_it_says() {
        let scratch = Scratch::new("notebook");
        std::fs::write(scratch.0.join(fixture::MARKER), "").unwrap();
        let ide = Ide::in_memory(Plugins::new(vec![Box::new(NotebookPlugin)], Vec::new()));
        ide.update(|ide| ide.open_project(scratch.0.clone())).unwrap();

        assert_eq!(made(&ide, json!({})).unwrap(), (fixture::SCRATCH.to_string(), Provisioning::NewInstance, None));
        assert!(made(&ide, json!({ "workspace": fixture::SANDBOX })).is_err());
        let labelled = json!({ "workspace": fixture::SANDBOX, "workspace_options": { fixture::LABEL_FIELD: "mine" } });
        assert_eq!(made(&ide, labelled).unwrap(), (fixture::SANDBOX.to_string(), Provisioning::NewInstance, Some("mine".into())));
        assert!(made(&ide, json!({ "workspace": "worktree" })).is_err());
    }
}
