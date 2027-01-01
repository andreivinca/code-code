//! What the engine remembers of a chat between sessions: the thread it showed last, its
//! active threads (an agent can close one, with close_chat_thread), what the user last
//! picked for a thread's agent, and the threads it started in other folders than its own.

use std::path::{Path, PathBuf};

use agent_chat_model::active::{ActiveThread, ActiveThreads};
use agent_chat_model::choice::{AgentChoice, AgentChoices};
use code_code_core::Ide;
use code_code_core::ide::ProjectEntry;
use code_code_core::kept_chats::{ChatOwner, KeptActiveThread};
use code_code_core::paths::{config_dir, same_path, same_remote_folder};
use code_code_core::runtime::Model;
use code_code_core::state::ChatAgentChoice;
use loft_protocol::{HarnessId, PermissionMode, Project, ThreadId};
use serde_json::{Value, json};

use crate::closing;

/// The folder where the chats of code-code's windows and terminals on this computer keep the
/// messages not sent yet; `None` where the system has no config folder.
pub fn outbox_dir() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("outbox"))
}

/// The chat of an owner of a folder of a machine, as the engine remembers it.
#[derive(Clone)]
pub struct KeptChat {
    ide: Model<Ide>,
    /// The machine the chat's agents work on; `None` for this one.
    machine: Option<String>,
    /// The chat's folder there.
    dir: String,
    owner: ChatOwner,
}

impl KeptChat {
    /// The chat of `owner` of folder `dir` on `machine` (this one for `None`), as `ide`
    /// remembers it.
    pub fn new(ide: Model<Ide>, machine: Option<String>, dir: String, owner: ChatOwner) -> Self {
        Self { ide, machine, dir, owner }
    }

    /// The chat of `project`, as `ide` remembers it.
    pub fn of_project(ide: Model<Ide>, project: &ProjectEntry) -> Self {
        let reference = project.reference();
        Self::new(ide, reference.machine, project.dir().to_string_lossy().into_owned(), ChatOwner::Project(reference.path))
    }

    /// The thread the chat showed last.
    pub fn thread(&self) -> Option<ThreadId> {
        self.ide.read().state().borrow().chat_thread(self.machine.as_deref(), &self.dir, &self.owner).map(ThreadId)
    }

    /// Remember that the chat shows `thread`; saved with the next state write.
    pub fn set_thread(&self, thread: Option<&ThreadId>) {
        let thread = thread.map(|thread| thread.0.clone());
        self.ide.read().state().borrow_mut().set_chat_thread(self.machine.as_deref(), &self.dir, &self.owner, thread);
    }

    /// The machine the chat's agents work on; `None` for this one.
    pub fn machine(&self) -> &Option<String> {
        &self.machine
    }

    /// Close `thread` of the chat with everything it started, on its machine: it is among
    /// its active threads no longer. While something of it still runs, or is unsaved, it
    /// stays open unless `stop` says to end that; answers what.
    pub async fn close(self, thread: ThreadId, stop: bool) -> anyhow::Result<Vec<String>> {
        let project = match &self.owner {
            ChatOwner::Lead => None,
            ChatOwner::Project(path) => Some(path.clone()),
        };
        let running = closing::close(self.ide.clone(), self.machine.clone(), project, thread.clone(), stop).await?;
        if running.is_empty() {
            let mut active = self.list();
            active.retain(|entry| entry.id != thread);
            ActiveThreads::set(&self, active);
        }
        Ok(running)
    }

    /// Whether `folder`, a project of the machine's agent-chat host, is the chat's folder.
    pub fn is_in(&self, folder: &Project) -> bool {
        match &self.machine {
            Some(_) => same_remote_folder(&folder.root_path, Path::new(&self.dir)),
            None => same_path(Path::new(&folder.root_path), Path::new(&self.dir)),
        }
    }

    /// The threads the chat started in other folders.
    pub fn elsewhere(&self) -> Vec<String> {
        self.ide.read().chat_threads_elsewhere(self.machine.as_deref(), &self.dir)
    }

    /// Remember that the chat started `thread` in another folder.
    pub fn add_elsewhere(&self, thread: &ThreadId) {
        self.ide.update(|ide| ide.add_chat_thread_elsewhere(self.machine.as_deref(), &self.dir, thread.0.clone()));
    }
}

impl ActiveThreads for KeptChat {
    fn list(&self) -> Vec<ActiveThread> {
        self.ide
            .read()
            .active_chat_threads(self.machine.as_deref(), &self.dir, &self.owner)
            .into_iter()
            .map(|active| ActiveThread { id: ThreadId(active.thread), unread: active.unread, touched_at_ms: active.touched_at_ms })
            .collect()
    }

    fn set(&self, threads: Vec<ActiveThread>) {
        let threads = threads.into_iter().map(|active| KeptActiveThread { thread: active.id.0, unread: active.unread, touched_at_ms: active.touched_at_ms }).collect();
        self.ide.update(|ide| ide.set_active_chat_threads(self.machine.as_deref(), &self.dir, &self.owner, threads));
    }
}

/// The chat's new threads start with what was picked last.
impl AgentChoices for KeptChat {
    fn get(&self) -> Option<AgentChoice> {
        let choice = self.ide.read().chat_agent_choice(self.machine.as_deref(), &self.dir)?;
        Some(AgentChoice {
            agent: HarnessId(choice.agent),
            model: choice.model,
            effort: choice.effort,
            permission_mode: choice.permission_mode.and_then(|mode| serde_json::from_value(json!(mode)).ok()),
        })
    }

    fn set(&self, choice: AgentChoice) {
        let choice = ChatAgentChoice {
            machine: self.machine.clone(),
            dir: self.dir.clone(),
            agent: choice.agent.0,
            model: choice.model,
            effort: choice.effort,
            permission_mode: choice.permission_mode.and_then(mode_name),
        };
        self.ide.update(|ide| ide.set_chat_agent_choice(choice));
    }
}

/// `mode` as the protocol names it (`auto`, `full-access`, ...).
fn mode_name(mode: PermissionMode) -> Option<String> {
    match serde_json::to_value(mode) {
        Ok(Value::String(name)) => Some(name),
        _ => None,
    }
}
