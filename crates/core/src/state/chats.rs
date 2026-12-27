//! What is remembered of the chats of the projects and the Leads: the thread each showed
//! last, its active threads, those it started in other folders, what its new threads start
//! with, and the thread each project showed with its workspace.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::AppState;
use crate::kept_chats::{ChatOwner, KeptActiveThread, KeptChat};
use crate::paths;

/// The thread a folder's chat showed last, as kept before chats were told apart by owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatThread {
    /// The machine the chat's agents work on; `None` for this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// The folder they work in there.
    pub dir: String,
    /// The thread's id.
    pub thread: String,
}

/// The thread a project showed last, with the workspace that thread works in, and
/// whether the Projects panel lists its threads under its row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadSelection {
    /// The machine the project is on; `None` for this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// The project: what was opened, a project file or a folder.
    pub project: PathBuf,
    /// The thread's id; `None` when the project showed its original workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    /// Whether the rows of the project's threads at work are folded under its row.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub collapsed: bool,
}

/// A thread a chat started in another folder than its own, whose agent works there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatThreadElsewhere {
    /// The machine the chat's agents work on; `None` for this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// The chat's own folder there.
    pub dir: String,
    /// The thread's id.
    pub thread: String,
}

/// A thread an agent of this machine sent work to, which it is told of when that work is
/// done or needs an answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowedThread {
    /// The thread of this machine whose agent sent the work.
    pub by: String,
    /// The machine of the thread it sent it to; `None` for this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// The id of the thread it sent it to.
    pub thread: String,
    /// Whether it started that thread, which stops with its own.
    #[serde(default)]
    pub started: bool,
    /// The last turn the thread had when the work was sent: that one ending is not the
    /// work done. `None` when it had none, or when the work went into a running turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_turn: Option<String>,
    /// The approvals and questions it was told of.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub told: Vec<String>,
}

impl FollowedThread {
    /// Whether it is `thread` of `machine`.
    pub fn is(&self, machine: Option<&str>, thread: &str) -> bool {
        self.machine.as_deref() == machine && self.thread == thread
    }
}

/// A thread a folder's chat held active, as kept before chats were told apart by owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveChatThread {
    /// The machine the chat's agents work on; `None` for this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// The chat's folder there.
    pub dir: String,
    /// The thread's id.
    pub thread: String,
    /// It finished working while another thread showed, and has not shown since.
    #[serde(default)]
    pub unread: bool,
    /// When it last showed or worked, in milliseconds since the Unix epoch.
    pub touched_at_ms: i64,
}

/// What the user last picked in a chat for a thread's agent, which the chat's new
/// threads start with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatAgentChoice {
    /// The machine the chat's agents work on; `None` for this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// The chat's folder there.
    pub dir: String,
    /// The agent (`claude`, `codex`, ...).
    pub agent: String,
    /// Its model; the agent's default when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Its reasoning effort; the model's default when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// Its permission mode (`auto`, `full-access`, ...); the agent's default when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
}

impl AppState {
    /// The thread the chat of `owner` of folder `dir` on `machine` (this one for `None`)
    /// showed last; `None` when it showed its list of threads.
    pub fn chat_thread(&self, machine: Option<&str>, dir: &str, owner: &ChatOwner) -> Option<String> {
        self.kept_chat(machine, dir, owner).shown
    }

    /// Remember that the chat of `owner` of folder `dir` on `machine` shows `thread`, or
    /// its list of threads for `None`.
    pub fn set_chat_thread(&mut self, machine: Option<&str>, dir: &str, owner: &ChatOwner, thread: Option<String>) {
        self.change_chat(machine, dir, owner, |chat| chat.shown = thread);
    }

    /// The thread the project at `project` on `machine` (this one for `None`) showed
    /// last with its workspace.
    pub fn thread_selection(&self, machine: Option<&str>, project: &Path) -> Option<String> {
        self.selection_of(machine, project).and_then(|selection| selection.thread.clone())
    }

    /// Remember that the project at `project` on `machine` shows `thread` with its
    /// workspace, or its original workspace for `None`.
    pub fn set_thread_selection(&mut self, machine: Option<&str>, project: &Path, thread: Option<String>) -> bool {
        self.change_selection(machine, project, |selection| selection.thread = thread)
    }

    /// Whether the rows of the threads at work of the project at `project` on `machine`
    /// are folded under its row.
    pub fn thread_rows_collapsed(&self, machine: Option<&str>, project: &Path) -> bool {
        self.selection_of(machine, project).is_some_and(|selection| selection.collapsed)
    }

    /// Fold the rows of the threads at work of the project at `project` on `machine`
    /// under its row, or unfold them.
    pub fn toggle_thread_rows(&mut self, machine: Option<&str>, project: &Path) {
        self.change_selection(machine, project, |selection| selection.collapsed = !selection.collapsed);
    }

    /// What is kept of the project at `project` on `machine`.
    fn selection_of(&self, machine: Option<&str>, project: &Path) -> Option<&ThreadSelection> {
        self.thread_selections.iter().find(|selection| selection.machine.as_deref() == machine && paths::same_path(&selection.project, project))
    }

    /// Change what is kept of the project at `project` on `machine` as `change` does,
    /// and say whether it changed; nothing is kept of a project left as it starts.
    fn change_selection(&mut self, machine: Option<&str>, project: &Path, change: impl FnOnce(&mut ThreadSelection)) -> bool {
        let before = self.selection_of(machine, project).cloned();
        let mut selection = before.clone().unwrap_or_else(|| ThreadSelection { machine: machine.map(str::to_string), project: project.to_path_buf(), thread: None, collapsed: false });
        change(&mut selection);
        let kept = (selection.thread.is_some() || selection.collapsed).then_some(selection);
        if kept == before {
            return false;
        }
        self.thread_selections.retain(|selection| selection.machine.as_deref() != machine || !paths::same_path(&selection.project, project));
        self.thread_selections.extend(kept);
        true
    }

    /// The threads the chat of folder `dir` on `machine` (this one for `None`) started
    /// in other folders.
    pub fn chat_threads_elsewhere(&self, machine: Option<&str>, dir: &str) -> Vec<String> {
        self.chat_threads_elsewhere
            .iter()
            .filter(|elsewhere| elsewhere.machine.as_deref() == machine && elsewhere.dir == dir)
            .map(|elsewhere| elsewhere.thread.clone())
            .collect()
    }

    /// The folder of the chat on `machine` (this one for `None`) that started `thread` in
    /// another folder, if one did.
    pub fn chat_of_thread_elsewhere(&self, machine: Option<&str>, thread: &str) -> Option<&str> {
        self.chat_threads_elsewhere
            .iter()
            .find(|elsewhere| elsewhere.machine.as_deref() == machine && elsewhere.thread == thread)
            .map(|elsewhere| elsewhere.dir.as_str())
    }

    /// Remember that the chat of folder `dir` on `machine` started `thread` in another folder.
    pub fn add_chat_thread_elsewhere(&mut self, machine: Option<&str>, dir: &str, thread: String) {
        let elsewhere = ChatThreadElsewhere { machine: machine.map(str::to_string), dir: dir.to_string(), thread };
        if !self.chat_threads_elsewhere.contains(&elsewhere) {
            self.chat_threads_elsewhere.push(elsewhere);
        }
    }

    /// Have `followed.by` follow that thread, for the work it sent last; it stays one it
    /// started.
    pub fn follow_thread(&mut self, followed: FollowedThread) {
        let before = self.unfollow_thread(&followed.by, followed.machine.as_deref(), &followed.thread);
        let started = followed.started || before.is_some_and(|before| before.started);
        self.followed_threads.push(FollowedThread { started, ..followed });
    }

    /// Have `by` follow `thread` of `machine` no more; what it followed it with, if it did.
    pub fn unfollow_thread(&mut self, by: &str, machine: Option<&str>, thread: &str) -> Option<FollowedThread> {
        let ix = self.followed_threads.iter().position(|followed| followed.by == by && followed.is(machine, thread))?;
        Some(self.followed_threads.remove(ix))
    }

    /// The active threads of the chat of `owner` of folder `dir` on `machine` (this one
    /// for `None`), in the order they became active.
    pub fn active_chat_threads(&self, machine: Option<&str>, dir: &str, owner: &ChatOwner) -> Vec<KeptActiveThread> {
        self.kept_chat(machine, dir, owner).active
    }

    /// Make `threads` the active threads of the chat of `owner` of folder `dir` on
    /// `machine`, in their order; the other chats' stay as they are.
    pub fn set_active_chat_threads(&mut self, machine: Option<&str>, dir: &str, owner: &ChatOwner, threads: Vec<KeptActiveThread>) {
        self.change_chat(machine, dir, owner, |chat| chat.active = threads);
    }

    /// What the chat of `owner` of folder `dir` on `machine` keeps.
    fn kept_chat(&self, machine: Option<&str>, dir: &str, owner: &ChatOwner) -> KeptChat {
        self.chats.get(&machine.map(str::to_string), dir, owner, || self.folder_chat(machine, dir))
    }

    /// Change what the chat of `owner` of folder `dir` on `machine` keeps as `change` says.
    fn change_chat(&mut self, machine: Option<&str>, dir: &str, owner: &ChatOwner, change: impl FnOnce(&mut KeptChat)) {
        let folder_chat = self.folder_chat(machine, dir);
        self.chats.change(&machine.map(str::to_string), dir, owner, || folder_chat, change);
    }

    /// What the chat of folder `dir` on `machine` kept before chats were told apart by
    /// owner.
    fn folder_chat(&self, machine: Option<&str>, dir: &str) -> KeptChat {
        let of_folder = |kept_machine: &Option<String>, kept_dir: &str| kept_machine.as_deref() == machine && kept_dir == dir;
        KeptChat {
            shown: self.chat_threads.iter().find(|shown| of_folder(&shown.machine, &shown.dir)).map(|shown| shown.thread.clone()),
            active: self
                .active_chat_threads
                .iter()
                .filter(|active| of_folder(&active.machine, &active.dir))
                .map(|active| KeptActiveThread { thread: active.thread.clone(), unread: active.unread, touched_at_ms: active.touched_at_ms })
                .collect(),
            ..KeptChat::default()
        }
    }

    /// What the user last picked in the chat of folder `dir` on `machine` (this one for
    /// `None`), if they picked anything there.
    pub fn chat_agent_choice(&self, machine: Option<&str>, dir: &str) -> Option<ChatAgentChoice> {
        self.chat_agent_choices.iter().find(|choice| choice.machine.as_deref() == machine && choice.dir == dir).cloned()
    }

    /// Remember `choice` for its chat, in place of what was picked there before.
    pub fn set_chat_agent_choice(&mut self, choice: ChatAgentChoice) {
        self.chat_agent_choices.retain(|had| had.machine != choice.machine || had.dir != choice.dir);
        self.chat_agent_choices.push(choice);
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;

    use super::{ActiveChatThread, AppState, ChatAgentChoice, ChatThread, FollowedThread};
    use crate::kept_chats::{ChatOwner, KeptActiveThread};

    #[test]
    fn each_chat_keeps_its_own_active_threads() {
        let active = |thread: &str| KeptActiveThread { thread: thread.into(), unread: false, touched_at_ms: 1000 };
        let api = ChatOwner::Project("/src/api/Api.slnx".into());
        let mut state = AppState::first();
        state.set_active_chat_threads(None, "/src/api", &api, vec![active("first"), active("second")]);
        state.set_active_chat_threads(Some("workpc"), "/src/api", &api, vec![active("remote")]);
        state.set_active_chat_threads(None, "/src/api", &api, vec![active("second")]);
        assert_eq!(state.active_chat_threads(None, "/src/api", &api), vec![active("second")]);
        assert_eq!(state.active_chat_threads(Some("workpc"), "/src/api", &api), vec![active("remote")]);
        assert_eq!(state.active_chat_threads(None, "/src/api", &ChatOwner::Lead), vec![]);
        assert_eq!(state.active_chat_threads(None, "/elsewhere", &api), vec![]);
    }

    /// What a folder's chat kept before chats were told apart by owner is where each
    /// chat of the folder starts, and stays for the others.
    #[test]
    fn the_chats_of_two_solutions_of_a_folder_start_from_its_old_chat() {
        let mut state = AppState::first();
        state.chat_threads.push(ChatThread { machine: None, dir: "/src".into(), thread: "old".into() });
        state.active_chat_threads.push(ActiveChatThread { machine: None, dir: "/src".into(), thread: "a".into(), unread: true, touched_at_ms: 5 });
        let (api, web) = (ChatOwner::Project("/src/Api.slnx".into()), ChatOwner::Project("/src/Web.slnx".into()));
        state.set_chat_thread(None, "/src", &api, None);
        state.set_active_chat_threads(None, "/src", &api, Vec::new());
        assert_eq!(state.chat_thread(None, "/src", &api), None);
        assert_eq!(state.active_chat_threads(None, "/src", &api), vec![]);
        assert_eq!(state.chat_thread(None, "/src", &web).as_deref(), Some("old"));
        assert_eq!(state.active_chat_threads(None, "/src", &web), vec![KeptActiveThread { thread: "a".into(), unread: true, touched_at_ms: 5 }]);
    }

    #[test]
    fn each_chat_remembers_only_its_last_agent_choice() {
        let choice = |machine: Option<&str>, model: &str| ChatAgentChoice {
            machine: machine.map(str::to_string),
            dir: "/src/api".into(),
            agent: "claude".into(),
            model: Some(model.into()),
            effort: None,
            permission_mode: Some("auto".into()),
        };
        let mut state = AppState::first();
        state.set_chat_agent_choice(choice(None, "opus"));
        state.set_chat_agent_choice(choice(Some("workpc"), "sonnet"));
        state.set_chat_agent_choice(choice(None, "haiku"));
        assert_eq!(state.chat_agent_choice(None, "/src/api"), Some(choice(None, "haiku")));
        assert_eq!(state.chat_agent_choice(Some("workpc"), "/src/api"), Some(choice(Some("workpc"), "sonnet")));
        assert_eq!(state.chat_agent_choice(None, "/elsewhere"), None);
        assert_eq!(state.chat_agent_choices.len(), 2);
    }

    #[test]
    fn each_chat_remembers_its_own_thread_until_its_list_shows() {
        let api = ChatOwner::Project("/src/api".into());
        let mut state = AppState::first();
        state.set_chat_thread(None, "/home/me", &ChatOwner::Lead, Some("lead".into()));
        state.set_chat_thread(Some("workpc"), "/home/me", &ChatOwner::Lead, Some("remote".into()));
        state.set_chat_thread(None, "/src/api", &api, Some("first".into()));
        state.set_chat_thread(None, "/src/api", &api, Some("second".into()));
        assert_eq!(state.chat_thread(None, "/home/me", &ChatOwner::Lead).as_deref(), Some("lead"));
        assert_eq!(state.chat_thread(Some("workpc"), "/home/me", &ChatOwner::Lead).as_deref(), Some("remote"));
        assert_eq!(state.chat_thread(None, "/src/api", &api).as_deref(), Some("second"));
        assert_eq!(state.chat_thread(None, "/src/api", &ChatOwner::Lead), None);
        state.set_chat_thread(None, "/src/api", &api, None);
        assert_eq!(state.chat_thread(None, "/src/api", &api), None);
    }

    #[test]
    fn each_chat_lists_the_threads_it_started_elsewhere() {
        let mut state = AppState::first();
        state.add_chat_thread_elsewhere(None, "/home/me", "mockups".into());
        state.add_chat_thread_elsewhere(None, "/home/me", "mockups".into());
        state.add_chat_thread_elsewhere(Some("workpc"), "/home/me", "remote".into());
        assert_eq!(state.chat_threads_elsewhere(None, "/home/me"), ["mockups"]);
        assert_eq!(state.chat_threads_elsewhere(Some("workpc"), "/home/me"), ["remote"]);
        assert!(state.chat_threads_elsewhere(None, "/src/api").is_empty());
        assert_eq!(state.chat_of_thread_elsewhere(None, "mockups"), Some("/home/me"));
        assert_eq!(state.chat_of_thread_elsewhere(None, "remote"), None);
    }

    #[test]
    fn a_thread_follows_another_once_for_the_work_it_sent_last() {
        let sent = |machine: Option<&str>, started, after: Option<&str>| FollowedThread {
            by: "lead".into(),
            machine: machine.map(str::to_string),
            thread: "t1".into(),
            started,
            after_turn: after.map(str::to_string),
            told: Vec::new(),
        };
        let mut state = AppState::first();
        state.follow_thread(sent(None, true, None));
        state.follow_thread(sent(Some("workpc"), false, None));
        state.follow_thread(sent(None, false, Some("turn-1")));
        assert_eq!(state.followed_threads, [sent(Some("workpc"), false, None), sent(None, true, Some("turn-1"))]);
        assert_eq!(state.unfollow_thread("other", None, "t1"), None);
        assert_eq!(state.unfollow_thread("lead", None, "t1"), Some(sent(None, true, Some("turn-1"))));
        assert_eq!(state.followed_threads, [sent(Some("workpc"), false, None)]);
    }

    #[test]
    fn a_project_keeps_the_thread_it_showed_and_its_folded_threads_apart() {
        let older: AppState = serde_json::from_value(json!({ "thread_selections": [{ "project": "/src/app.sln", "thread": "t1" }] })).unwrap();
        let mut state = older;
        let app = Path::new("/src/app.sln");
        assert_eq!(state.thread_selection(None, app).as_deref(), Some("t1"));
        assert!(!state.thread_rows_collapsed(None, app));

        state.toggle_thread_rows(None, app);
        assert!(state.set_thread_selection(None, app, None));
        assert!(state.thread_rows_collapsed(None, app), "showing the original leaves the rows folded");
        assert_eq!(state.thread_selection(None, app), None);
        assert!(!state.thread_rows_collapsed(Some("workpc"), app), "another machine's project is another");

        state.toggle_thread_rows(None, app);
        assert!(state.thread_selections.is_empty(), "nothing is kept of a project left as it starts");
    }
}
