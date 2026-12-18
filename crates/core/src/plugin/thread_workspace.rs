//! The workspaces a project's chat threads work in. A project's plugin says what a new
//! thread of the project can work in ([`ProjectPlugin::thread_choices`](super::ProjectPlugin::thread_choices)):
//! each choice has a stable id, says what the thread shares with the original project,
//! may ask for settings with a [`Form`], and tells the engine how to give the thread
//! its workspace ([`Provisioning`]). The engine, the window, the chat's host, MCP and
//! other machines handle every choice the same way, so a plugin adds one without a
//! case of its own anywhere else.
//!
//! A plugin left as it is offers one choice, which shares the original project. The
//! plugins of files and the plain folder offer [`checkout_choices`]: the original
//! checkout, and a new Git worktree of it when the project is in a repository.

use std::future::ready;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::view::{FieldKind, Form, FormField, FormValues, PluginFuture};
use crate::git::{self, CheckedOut};
use crate::{paths, runtime};

/// The id of the choice that works in the original project itself.
pub const LOCAL: &str = "local";

/// The id of the choice that works in a new Git worktree of the original checkout.
pub const WORKTREE: &str = "worktree";

/// The field of [`ThreadChoices::chooser`] holding the id of the choice picked.
pub const CHOICE_FIELD: &str = "workspace";

/// How the engine gives a thread the workspace of a choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provisioning {
    /// The thread works in the original project: its model, documents, terminals and
    /// processes are the original's.
    ReuseOriginal,
    /// A Git checkout of the thread's own, where the plugin opens the counterpart of the
    /// original project. The only provisioning that takes a branch and a pinned commit.
    MappedCheckout,
    /// A model of the thread's own, which the plugin makes for it
    /// ([`ProjectPlugin::open_thread`](super::ProjectPlugin::open_thread)), even at the
    /// original's path.
    NewInstance,
}

impl Provisioning {
    /// Whether the thread's workspace is the original project's files on disk, so Git
    /// and the Changes panel see what it does there.
    pub fn works_in_files(self) -> bool {
        matches!(self, Provisioning::ReuseOriginal | Provisioning::MappedCheckout)
    }
}

/// One of the workspaces a new thread of a project can work in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThreadChoice {
    /// Its id, stable and unique among its plugin's choices (`local`, `worktree`).
    pub id: String,
    /// What the user picks (`Worktree`).
    pub label: String,
    /// What the thread shares with the original project and with other threads.
    pub description: String,
    /// The settings it asks for, if any; [`ProjectPlugin::configure_thread`](super::ProjectPlugin::configure_thread) checks them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form: Option<Form>,
    pub provisioning: Provisioning,
    /// Why it cannot be chosen now (a detached HEAD), shown rather than hidden.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<String>,
}

impl ThreadChoice {
    /// The choice that works in the original project.
    pub fn local(description: impl Into<String>) -> Self {
        Self { id: LOCAL.into(), label: "Local".into(), description: description.into(), form: None, provisioning: Provisioning::ReuseOriginal, unavailable: None }
    }

    /// The choice that works in a new Git worktree, unavailable for the reason given.
    pub fn worktree(description: impl Into<String>, unavailable: Option<String>) -> Self {
        Self { id: WORKTREE.into(), label: "Worktree".into(), description: description.into(), form: None, provisioning: Provisioning::MappedCheckout, unavailable }
    }
}

/// Who asks for a new thread, which decides the choice it starts with when it names none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Requester {
    /// A person, with the project's **+**.
    Person,
    /// An agent or another program, over MCP (the Lead, an external client).
    Agent,
}

/// What a new thread of a project can work in, and what it starts with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThreadChoices {
    pub choices: Vec<ThreadChoice>,
    /// The id of the choice a person's new thread starts with.
    pub default: String,
    /// The id of the choice a thread an agent starts works in when it names none; the
    /// same as [`Self::default`] when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_default: Option<String>,
}

impl ThreadChoices {
    /// Only the original project, which every thread shares: what a plugin offers
    /// unless it says otherwise.
    pub fn original_only() -> Self {
        Self { choices: vec![ThreadChoice::local("The project itself, shared with the other threads")], default: LOCAL.into(), agent_default: None }
    }

    /// The choice `id`.
    pub fn get(&self, id: &str) -> Option<&ThreadChoice> {
        self.choices.iter().find(|choice| choice.id == id)
    }

    /// Whether there is something to choose: more than one choice, or one with settings.
    pub fn asks(&self) -> bool {
        self.choices.len() > 1 || self.choices.iter().any(|choice| choice.form.is_some())
    }

    /// Whether a person's **+** makes a thread at once, in the default choice: when there
    /// is nothing to choose, or the choices are the project's checkout and a worktree of
    /// it, without settings, the checkout first, which the thread may leave for the
    /// worktree until its first message. Otherwise the person chooses each time.
    pub fn starts_at_once(&self) -> bool {
        let checkouts = self.choices.iter().all(|choice| choice.form.is_none() && choice.provisioning.works_in_files());
        let in_original = self.get(&self.default).is_some_and(|choice| choice.provisioning == Provisioning::ReuseOriginal);
        !self.asks() || (checkouts && in_original)
    }

    /// The form a person picks one of the choices with, the default first picked, each
    /// one's label and what its thread shares, or why it cannot be chosen now; `None`
    /// when there is one choice only. The choice picked asks for its settings next, with
    /// its own form.
    pub fn chooser(&self) -> Option<Form> {
        if self.choices.len() < 2 {
            return None;
        }
        let options = self
            .choices
            .iter()
            .map(|choice| {
                let says = choice.unavailable.as_ref().unwrap_or(&choice.description);
                (choice.id.clone(), format!("{}: {says}", choice.label))
            })
            .collect();
        let field = FormField::new(CHOICE_FIELD, "Works in", FieldKind::Choice(options)).value(&self.default).required();
        Some(Form { title: "New thread".into(), fields: vec![field], submit: "Continue".into(), test: None })
    }

    /// Whether a thread of the choice `id` starts in the original project with the commit
    /// of its branch pinned, so that it may move to a worktree of its own until its first
    /// message: the choice works in the original, and a worktree can be made now.
    pub fn pins(&self, id: &str) -> bool {
        let worktree_possible = self.choices.iter().any(|offered| offered.provisioning == Provisioning::MappedCheckout && offered.unavailable.is_none());
        self.get(id).is_some_and(|choice| choice.provisioning == Provisioning::ReuseOriginal) && worktree_possible
    }

    /// Fail when the choices are not ones the engine can offer: none, an empty or
    /// repeated id, or a default that is not among them.
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(!self.choices.is_empty(), "The plugin offers no workspace for a thread");
        for (ix, choice) in self.choices.iter().enumerate() {
            anyhow::ensure!(!choice.id.trim().is_empty(), "A workspace choice has no id");
            anyhow::ensure!(!self.choices[..ix].iter().any(|other| other.id == choice.id), "Two workspace choices are called {}", choice.id);
        }
        for default in std::iter::once(&self.default).chain(&self.agent_default) {
            anyhow::ensure!(self.get(default).is_some(), "The default workspace {default} is not one of the choices");
        }
        Ok(())
    }

    /// The choice a new thread of `requester` works in: `explicit` when it names one,
    /// else the requester's default. Fails, saying why, when that choice is not offered
    /// or cannot be chosen now; it never falls back to another one.
    pub fn choose(&self, requester: Requester, explicit: Option<&str>) -> anyhow::Result<&ThreadChoice> {
        let id = match (explicit, requester) {
            (Some(id), _) => id,
            (None, Requester::Person) => &self.default,
            (None, Requester::Agent) => self.agent_default.as_deref().unwrap_or(&self.default),
        };
        let choice = self.get(id).ok_or_else(|| {
            let offered: Vec<&str> = self.choices.iter().map(|choice| choice.id.as_str()).collect();
            anyhow::anyhow!("This project's threads cannot work in \"{id}\"; it offers {}", offered.join(", "))
        })?;
        if let Some(reason) = &choice.unavailable {
            anyhow::bail!("{}: {reason}", choice.label);
        }
        Ok(choice)
    }
}

/// What a plugin keeps of the settings of a configured choice, with the thread: no
/// secret, and opaque to everything but the plugin, which reads it by its version.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadSettings {
    pub version: u32,
    pub value: String,
}

/// A choice the plugin checked, with the settings it keeps for the thread.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfiguredThread {
    pub settings: Option<ThreadSettings>,
    /// What the thread's workspace is called where threads are listed, when its
    /// choice's label does not say enough.
    pub label: Option<String>,
}

/// A choice of where a new thread works, checked and set up on the machine of its
/// project, ready for the chat's host to bind the thread to: what code-code's chat
/// adapter makes the thread's binding of. It holds no secret: only what the plugin
/// keeps of the settings typed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreparedThread {
    /// What was opened as the project (a project file or a folder), on its machine.
    pub project: PathBuf,
    /// The kind of project: its plugin's, or `folder`.
    pub kind: String,
    /// Whether the project is its folder's files.
    pub files: bool,
    /// The id of the choice.
    pub choice: String,
    pub provisioning: Provisioning,
    pub configured: ConfiguredThread,
    /// Whether it starts in the original project with the commit of its branch pinned
    /// ([`ThreadChoices::pins`]): a person's new thread only.
    pub pinned: bool,
}

/// What a plugin opens a thread's own model with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadContext {
    /// The thread, as the chat's host knows it.
    pub thread: String,
    /// The id of its choice.
    pub choice: String,
    pub settings: Option<ThreadSettings>,
}

/// The choices of a project of files at `path`: the original checkout, and, in a Git
/// repository, a new worktree from the branch checked out there. A new thread starts in
/// the original unless a worktree is asked for. Git runs off the engine's thread.
pub fn checkout_choices(path: &Path) -> PluginFuture<ThreadChoices> {
    let dir = paths::folder_of(path).to_path_buf();
    Box::pin(async move { Ok(runtime::background(move || checkout_choices_in(&dir)).await) })
}

/// The choices of a project of files in the folder `dir`, as [`checkout_choices`] lists
/// them, Git running on the caller's thread.
pub fn checkout_choices_in(dir: &Path) -> ThreadChoices {
    checkout_choices_of(inspect(dir))
}

/// What Git says of the checkout of `dir`; when Git cannot run, a repository is told
/// apart from a plain folder by its files.
fn inspect(dir: &Path) -> Result<CheckedOut, String> {
    match git::checked_out(dir) {
        Err(_) if git::current_branch(dir).is_none() => Ok(CheckedOut::Nothing),
        other => other,
    }
}

/// The choices of a checkout Git described as `checked_out`.
fn checkout_choices_of(checked_out: Result<CheckedOut, String>) -> ThreadChoices {
    let local = |branch: &str| ThreadChoice::local(format!("The original project's files, on {branch}, uncommitted changes included, shared with the other local threads"));
    let worktree = match checked_out {
        Ok(CheckedOut::Nothing) => return ThreadChoices::original_only(),
        Ok(CheckedOut::Branch { branch, .. }) => {
            let description = format!("A new worktree of its own, from the last commit of {branch}, without uncommitted changes");
            return ThreadChoices { choices: vec![local(&branch), ThreadChoice::worktree(description, None)], default: LOCAL.into(), agent_default: None };
        }
        Ok(CheckedOut::NoBranch { .. }) => "A new worktree starts from a checked-out branch with a commit; check one out, or start a local thread".to_string(),
        Err(error) => format!("Git could not tell what is checked out: {error}"),
    };
    let description = "A new worktree of its own, from the last commit of the branch checked out".to_string();
    ThreadChoices { choices: vec![local("the branch checked out"), ThreadChoice::worktree(description, Some(worktree))], default: LOCAL.into(), agent_default: None }
}

/// Check `values` of `choice` the way every choice is checked before its plugin sees
/// them: the choice must be one that can be chosen now, and its required fields filled.
pub fn ensure_choosable(choice: &ThreadChoice, values: &FormValues) -> anyhow::Result<()> {
    if let Some(reason) = &choice.unavailable {
        anyhow::bail!("{}: {reason}", choice.label);
    }
    match &choice.form {
        Some(form) => form.ensure_required(values),
        None => Ok(()),
    }
}

/// What a plugin answers for a choice without settings.
pub fn no_settings() -> PluginFuture<ConfiguredThread> {
    Box::pin(ready(Ok(ConfiguredThread::default())))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn choices(ids: &[&str], default: &str) -> ThreadChoices {
        let choices = ids.iter().map(|id| ThreadChoice { id: id.to_string(), ..ThreadChoice::local("") }).collect();
        ThreadChoices { choices, default: default.into(), agent_default: None }
    }

    #[test]
    fn choices_need_unique_ids_and_a_default_among_them() {
        assert!(choices(&["a", "b"], "b").validate().is_ok());
        assert!(choices(&[], "a").validate().is_err());
        assert!(choices(&["a", "a"], "a").validate().is_err());
        assert!(choices(&["a", ""], "a").validate().is_err());
        assert!(choices(&["a"], "b").validate().is_err());
        let mut agent = choices(&["a", "b"], "a");
        agent.agent_default = Some("c".into());
        assert!(agent.validate().is_err());
    }

    #[test]
    fn a_new_thread_works_locally_unless_a_worktree_is_asked_for() {
        let repo = checkout_choices_of(Ok(CheckedOut::Branch { root: PathBuf::from("/src"), branch: "develop".into() }));
        assert!(repo.validate().is_ok());
        assert_eq!(repo.choose(Requester::Person, None).unwrap().id, LOCAL);
        assert_eq!(repo.choose(Requester::Agent, None).unwrap().id, LOCAL);
        assert_eq!(repo.choose(Requester::Person, Some(WORKTREE)).unwrap().provisioning, Provisioning::MappedCheckout);
        assert_eq!(repo.choose(Requester::Agent, Some(WORKTREE)).unwrap().provisioning, Provisioning::MappedCheckout);
        assert!(repo.choose(Requester::Agent, Some("sandbox")).is_err());
    }

    #[test]
    fn a_git_project_starts_a_thread_at_once_and_a_plugin_with_settings_asks() {
        let repo = checkout_choices_of(Ok(CheckedOut::Branch { root: PathBuf::from("/src"), branch: "develop".into() }));
        assert!(repo.starts_at_once());
        assert!(repo.pins(LOCAL) && !repo.pins(WORKTREE));
        let no_branch = checkout_choices_of(Ok(CheckedOut::NoBranch { root: PathBuf::from("/src") }));
        assert!(no_branch.starts_at_once() && !no_branch.pins(LOCAL));
        assert!(ThreadChoices::original_only().starts_at_once() && ThreadChoices::original_only().chooser().is_none());

        let form = Form { title: "Sandbox".into(), fields: vec![FormField::new("label", "Label", FieldKind::Text).required()], submit: "Start".into(), test: None };
        let scratch = ThreadChoice { id: "scratch".into(), label: "Scratch".into(), description: "Its own notebook".into(), form: None, provisioning: Provisioning::NewInstance, unavailable: None };
        let sandbox = ThreadChoice { id: "sandbox".into(), label: "Sandbox".into(), description: "A labelled one".into(), form: Some(form), provisioning: Provisioning::NewInstance, unavailable: None };
        let plugin = ThreadChoices { choices: vec![scratch, sandbox.clone()], default: "scratch".into(), agent_default: None };
        assert!(!plugin.starts_at_once() && !plugin.pins("scratch"));
        let chooser = plugin.chooser().unwrap();
        assert_eq!(chooser.fields[0].value, "scratch");
        assert_eq!(chooser.fields[0].kind, FieldKind::Choice(vec![("scratch".into(), "Scratch: Its own notebook".into()), ("sandbox".into(), "Sandbox: A labelled one".into())]));
        let alone = ThreadChoices { choices: vec![sandbox], default: "sandbox".into(), agent_default: None };
        assert!(!alone.starts_at_once() && alone.chooser().is_none());
    }

    #[test]
    fn outside_a_repository_threads_work_in_the_original() {
        let folder = checkout_choices_of(Ok(CheckedOut::Nothing));
        assert_eq!(folder.choose(Requester::Person, None).unwrap().id, LOCAL);
        assert!(!folder.asks());
        assert!(folder.choose(Requester::Person, Some(WORKTREE)).is_err());
    }

    #[test]
    fn a_worktree_that_cannot_start_is_an_error_not_local_work() {
        for checked_out in [Ok(CheckedOut::NoBranch { root: PathBuf::from("/src") }), Err("git: not found".to_string())] {
            let choices = checkout_choices_of(checked_out);
            assert!(choices.validate().is_ok());
            assert!(choices.choose(Requester::Person, Some(WORKTREE)).is_err());
            assert_eq!(choices.choose(Requester::Person, None).unwrap().id, LOCAL);
            assert_eq!(choices.choose(Requester::Agent, None).unwrap().id, LOCAL);
        }
    }
}
