//! Remote plugins: other machines (another machine's code-code, say), whose projects
//! and Lead are shown and driven here like this machine's own.
//!
//! A [`RemotePlugin`] owns the whole integration: the Add Machine entry and the
//! palette steps that find a machine ([`Flow`]), the connection, and bringing its
//! machines back after a restart. What it hands the engine is a [`RemoteMachine`],
//! whose projects are [`RemoteWorkspace`]s: read as a [`WorkspaceState`], changed
//! with [`Command`]s, like a local workspace; its Lead is a chat with the agent-chat
//! host there ([`RemoteMachine::open_chat`]). A plugin may also serve this engine's
//! projects and chats to others ([`RemotePlugin::serve`]).

use std::cell::Ref;
use std::path::PathBuf;
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use smol::channel::Receiver;

use crate::Ide;
use crate::chat::ChatLink;
use crate::core_seat::CoreSeat;
use crate::events::{Events, FrontendId, WorkspaceId};
use crate::ide::{ProjectRef, ThreadBinding};
pub use crate::plugin::callers::{Blocked, Caller, CallerChange, Callers, Connected, Dismissal};
pub use crate::plugin::machine_load::{LoadBar, LoadRefresh, MachineLoad, Usage};
pub use crate::plugin::test_machine::{OfferedTests, SentTests, TestsHeard, TestsOf, TestsThere, removal_detail};
use crate::plugin::view::{Form, FormValues};
use crate::plugin::{PreparedThread, ThreadChoices};
use crate::runtime::{LocalFuture, Model};
use crate::sent_files::FileList;
use crate::workspace::{Command, Pending, WorkspaceState};

/// A kind of remote machine: how to find one, reach it, and bring it back after a restart.
pub trait RemotePlugin {
    /// What saved machines and projects of this plugin are filed under.
    fn kind(&self) -> &'static str;

    /// The Add Machine menu entry that starts [`Self::add_flow`].
    fn add_label(&self) -> &'static str;

    /// The palette steps that find a machine and connect to it.
    fn add_flow(&self, events: &Events) -> Box<dyn Flow>;

    /// The palette steps that change how the machine added as `machine` is reached,
    /// ending with [`Found::Edited`].
    fn edit_flow(&self, machine: &str, events: &Events) -> Box<dyn Flow>;

    /// A machine as [`RemoteMachine::saved`] described it, not connected yet.
    fn restore_machine(&self, saved: &Value, events: &Events) -> anyhow::Result<Rc<dyn RemoteMachine>>;

    /// The machine to reach in place of the one added as `was`, as `saved` describes it: what
    /// `saved` leaves out stays as it was.
    fn restore_edited(&self, _was: &str, saved: &Value, events: &Events) -> anyhow::Result<Rc<dyn RemoteMachine>> {
        self.restore_machine(saved, events)
    }

    /// A project as [`RemoteWorkspace::saved`] described it, not connected yet.
    fn restore(&self, saved: &Value, events: &Events) -> anyhow::Result<RemoteProject>;

    /// What `tools/list` says of the plugin's MCP tools.
    fn agent_tools(&self) -> Vec<Value> {
        Vec::new()
    }

    /// Run MCP tool `name` of [`Self::agent_tools`].
    fn call_agent_tool(&self, name: &str, _args: Value, _events: &Events) -> LocalFuture<anyhow::Result<AgentToolReply>> {
        let name = name.to_string();
        Box::pin(async move { anyhow::bail!("Unknown tool: {name}") })
    }

    /// This machine's own engine, running as another process, for a UI to show: it is
    /// connected to, and started when none runs, once the UI connects it. `None` for a
    /// plugin that reaches other machines only.
    fn core(&self, _events: &Events) -> Option<Rc<dyn Core>> {
        None
    }

    /// This code-code, as it says it is to the machines it connects to; `None` for a plugin
    /// that says nothing of it.
    fn own_caller(&self) -> Option<Caller> {
        None
    }

    /// How busy this machine is now, measured for this call as the plugin measures it for
    /// others; `None` for a plugin that does not, or when it can't be measured.
    fn measure_load(&self) -> LocalFuture<Option<MachineLoad>> {
        Box::pin(std::future::ready(None))
    }

    /// Let others reach this engine's projects as this plugin's remote projects;
    /// `tools` runs the MCP tools they call, and `seat` tells this machine's UIs where
    /// the engine is. Called once, when the app starts.
    fn serve(&self, _ide: &Model<Ide>, _tools: Rc<dyn AgentTools>, _seat: &CoreSeat) -> anyhow::Result<()> {
        Ok(())
    }
}

/// What runs this engine's MCP tools, for those a remote plugin serves.
pub trait AgentTools {
    /// Bind editor-directed tools to the connection making the call.
    fn for_frontend(&self, _id: FrontendId) -> Option<Rc<dyn AgentTools>> {
        None
    }

    fn call(&self, name: String, args: Value) -> LocalFuture<Result<Value, String>>;

    /// What the chat's host of this machine keeps of thread `thread`: the workspace its
    /// chat bound it to, `None` for a thread bound to none.
    fn thread_binding(&self, thread: String) -> LocalFuture<Result<Option<ThreadBinding>, String>>;

    /// Run MCP tool `name` with `args` on the workspace the thread of `binding` works
    /// in, as a frontend showing that thread's workspace does: on the thread's project
    /// unless `args` name another target.
    fn call_in_thread(&self, binding: ThreadBinding, name: String, args: Value) -> LocalFuture<Result<Value, String>>;

    /// The workspaces a new thread of the chat of `project`, open here, can work in, as
    /// its plugin offers them now.
    fn thread_choices(&self, project: PathBuf) -> LocalFuture<Result<ThreadChoices, String>>;

    /// The workspace of a person's new thread of the chat of `project`, open here, of
    /// the choice `choice`, checked and set up with `values` of its form.
    fn configure_thread(&self, project: PathBuf, choice: String, values: FormValues) -> LocalFuture<Result<PreparedThread, String>>;
}

/// A plugin's answer to an MCP tool call.
pub struct AgentToolReply {
    pub value: Value,
    /// What the call found, for the engine to add.
    pub found: Option<Found>,
}

/// What a plugin found, for the engine to add.
#[derive(Clone)]
pub enum Found {
    /// A machine, to add to the machines and show.
    Machine(Rc<dyn RemoteMachine>),
    /// The machine added as `was`, reached as `machine` from now on.
    Edited { was: String, machine: Rc<dyn RemoteMachine> },
    /// Projects of a machine already added, to show the first of.
    Projects(Vec<RemoteProject>),
}

/// This computer, for people: the user code-code runs as, at its host name (`me@workpc`).
pub fn this_computer() -> String {
    let host = gethostname::gethostname().to_string_lossy().into_owned();
    match std::env::var("USER").or_else(|_| std::env::var("USERNAME")) {
        Ok(user) if !user.is_empty() => format!("{user}@{host}"),
        _ => host,
    }
}

/// Another machine: its projects and its Lead, the chat whose agents lead the work
/// there, in its home folder.
pub trait RemoteMachine {
    /// Its name, for people and agents ("build-server"); also the
    /// [`RemoteWorkspace::location`] of its workspaces. For a machine another machine
    /// added, the names of the machines it is reached through come first
    /// ([`crate::machine_name`]).
    fn name(&self) -> String;

    fn connection(&self) -> Connection;

    /// The computer it is, as it said when last connected: the user its code-code runs
    /// as, at its host name (`me@workpc`); `None` until it has said.
    fn computer(&self) -> Option<String>;

    /// The warning to show of it when its code-code speaks another protocol than this
    /// one: it is connected all the same, and what one says that the other doesn't know
    /// fails. `None` while it speaks this one, or until it has said.
    fn mismatch(&self) -> Option<String>;

    /// How busy it is, as it last said ([`Event::MachineLoadChanged`](crate::events::Event::MachineLoadChanged));
    /// `None` while not connected, until it has said, or when its code-code is too old to say.
    fn load(&self) -> Option<MachineLoad>;

    /// Have it measure how busy it is at once; what it finds comes in [`Self::load`].
    fn refresh_load(&self);

    /// Whether the user is to see that it measures itself again ([`Self::refresh_load`]).
    fn is_refreshing_load(&self) -> bool;

    /// Who connects to it, as it last said ([`Event::CallersChanged`](crate::events::Event::CallersChanged));
    /// `None` while not connected, until it has said, or when its code-code is too old to say.
    fn callers(&self) -> Option<Callers>;

    /// Have it do what `change` says about one that connects to it.
    fn change_callers(&self, change: CallerChange) -> LocalFuture<anyhow::Result<()>>;

    /// Whether it runs the tests of the machines that reach it, as it last said
    /// ([`Event::TestMachinesChanged`](crate::events::Event::TestMachinesChanged)); `None` while
    /// not connected, until it has said, or when its code-code is too old to.
    fn is_test_machine(&self) -> Option<bool>;

    /// Have it run the tests of the machines that reach it from now on, or no longer.
    fn set_test_machine(&self, on: bool) -> LocalFuture<anyhow::Result<()>>;

    /// Offer it the files `list` lists, to run tests on: refused unless it is a test machine.
    fn offer_tests(&self, list: FileList) -> LocalFuture<anyhow::Result<OfferedTests>>;

    /// Says each time it removed this machine from those that connect to it: this one is to
    /// take it out of those it added. Asked once, when the engine takes the machine.
    fn removals(&self) -> Receiver<()>;

    /// Connect, unless connected or connecting; its projects come in [`Self::projects`].
    fn connect(&self);

    /// The projects it has open, all of them each time they change, for as long as it
    /// is connected. Asked once, when the engine takes the machine.
    fn projects(&self) -> Receiver<Vec<RemoteProject>>;

    /// The machines it added, reached through it, all of them each time they change,
    /// for as long as it is connected. Asked once, when the engine takes the machine.
    fn machines(&self) -> Receiver<Vec<Rc<dyn RemoteMachine>>>;

    /// Its home folder, where its Lead's agents work, as it said when last connected;
    /// `None` until it has said.
    fn home(&self) -> Option<PathBuf>;

    /// What its plugins open, as their menu entries say (`Open .net Solution...`), once it
    /// said; empty until then. They, not this machine's, know its projects.
    fn project_file_openings(&self) -> Vec<Opening>;

    /// The palette steps that open one of its project files, or one of its folders, there.
    fn open_flow(&self, opening: Opening) -> Box<dyn Flow>;

    /// Close its project at `path` there. One with unsaved changes there closes only
    /// when `discard` says to throw them away, as reviewed there for this call; the
    /// error lists the files they are in.
    fn close_project(&self, path: PathBuf, discard: bool) -> LocalFuture<anyhow::Result<()>>;

    /// What its project at `path` has unsaved in all its workspaces there, those no
    /// client shows too, reviewed there to close it by ([`Self::close_reviewed`]);
    /// `None` when its code-code is too old to review it.
    fn review_close(&self, path: PathBuf) -> LocalFuture<anyhow::Result<Option<RemoteCloseReview>>>;

    /// Close the project the review `review` reviewed there, as `how` says, unless it
    /// changed since: then it stays open, and is to be reviewed again.
    fn close_reviewed(&self, review: u64, how: ReviewedClose) -> LocalFuture<anyhow::Result<()>>;

    /// The forms its plugins make projects from (a SQL server's), by the kind of
    /// project, once it said; empty until then.
    fn creation_forms(&self) -> Vec<(String, Form)>;

    /// Try `values` of the creation form of `kind` there (connect to a SQL server from
    /// there), answering what was found.
    fn test_form(&self, kind: String, values: FormValues) -> LocalFuture<anyhow::Result<String>>;

    /// Make a project of `kind` there from `values` of its creation form, added to its list.
    fn create_project(&self, kind: String, values: FormValues) -> LocalFuture<anyhow::Result<RemoteProject>>;

    /// Run MCP tool `name` with `args` there.
    fn call_tool(&self, name: String, args: Value) -> LocalFuture<anyhow::Result<Value>>;

    /// A connection to the agent-chat host there, which runs the agents of its projects.
    fn open_chat(&self) -> LocalFuture<anyhow::Result<ChatLink>>;

    /// Change the machines its engine added as `change` says.
    fn change_machines(&self, change: MachineChange) -> LocalFuture<anyhow::Result<()>>;

    /// End the connection to it, until [`Self::connect`]: nothing else connects to it by
    /// itself. It goes on there.
    fn disconnect(&self);

    /// Stop showing it here: it was removed. It goes on there.
    fn forget(&self);

    /// What [`RemotePlugin::restore_machine`] takes to bring it back.
    fn saved(&self) -> Value;
}

/// This machine's own engine, running as another process (`code-code serve`): what a UI
/// shows as this machine, by the name [`HERE`](crate::machine_name::HERE).
pub trait Core: RemoteMachine {
    /// Connect to the engine, starting it when none runs, and again each time the connection
    /// ends; the user is told when that fails.
    fn keep_connected(&self);

    /// Wait until the engine took what this UI told it so far, or a moment passed: what the
    /// user typed last must reach it before the UI goes.
    fn settle(&self) -> LocalFuture<()>;

    /// The port the engine serves MCP on, once it said so.
    fn mcp_port(&self) -> Option<u16>;

    /// Whether the engine ends with the last UI attached to it, as one that a UI started does.
    fn ends_with_uis(&self) -> bool;

    /// End the engine, with every process of its projects and what is unsaved in them.
    fn stop(&self) -> LocalFuture<anyhow::Result<()>>;

    /// Have `window` run the engine's window tools, and its user answer what the engine asks,
    /// while this UI is the last one used.
    fn serve_window(&self, window: Rc<dyn Window>);

    /// Open the project at `path`, added to the engine's list if need be.
    fn open_project(&self, path: PathBuf) -> LocalFuture<anyhow::Result<RemoteProject>>;

    /// The user looks at the project at `path` now: calls that name no project act on it.
    fn project_shown(&self, path: PathBuf);

    /// Move the project at `path` to index `to` of the engine's list.
    fn move_project(&self, path: PathBuf, to: usize) -> LocalFuture<anyhow::Result<()>>;
}

/// A change of the machines an engine added, asked by a UI that shows it, or by another
/// machine's that reaches them through it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum MachineChange {
    /// Add the machine that `saved` brings back ([`RemotePlugin::restore_machine`]).
    Add { plugin: String, saved: Value },
    /// Reach the machine added as `was` as `saved` says from now on.
    Edit { was: String, plugin: String, saved: Value },
    /// Remove the machine added as `name`.
    Remove { name: String },
}

/// A UI of this machine, for what the engine it is attached to asks of its user's window.
pub trait Window {
    /// The names of its tools.
    fn tools(&self) -> Vec<String>;

    /// Run its tool `name` with `args`.
    fn call(&self, name: String, args: Value) -> LocalFuture<anyhow::Result<Value>>;

    /// Show `project`, in the workspace thread `thread` of its chat works in when one is
    /// given, answering once its machine knows this window's editors.
    fn show(&self, project: ProjectRef, thread: Option<String>) -> LocalFuture<anyhow::Result<()>>;

    /// Show `project`, of another machine, and run the tool `open_file` there with `args`,
    /// for this window's editors.
    fn open_file(&self, project: ProjectRef, args: Value) -> LocalFuture<anyhow::Result<Value>>;
}

/// A project a remote plugin found or restored, for the project list.
#[derive(Clone)]
pub struct RemoteProject {
    pub info: RemoteProjectInfo,
    pub workspace: Rc<dyn RemoteWorkspace>,
}

/// What the project list shows of a remote project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteProjectInfo {
    pub name: String,
    /// Its path where it runs.
    pub path: PathBuf,
    /// The folder holding its files there.
    pub dir: PathBuf,
    /// The kind of project: a project plugin's, or `folder`.
    pub kind: String,
    /// Its git branch.
    pub detail: String,
    /// Whose project it is a copy of, when a machine sent it to have its tests run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tests_of: Option<TestsOf>,
}

/// The thread a copy of a thread's workspace of a remote project is attached as, and the
/// revision of where that thread works it was found at: the machine there attaches it,
/// and runs tools on it, only while the thread still works there at that revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadTarget {
    pub thread: String,
    pub revision: u64,
}

/// What a project of another machine has unsaved in all its workspaces there, as that
/// machine reviewed it to close the project ([`RemoteMachine::review_close`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteCloseReview {
    /// The review that machine keeps, which [`RemoteMachine::close_reviewed`] names.
    pub review: u64,
    pub unsaved: Vec<UnsavedDocument>,
}

/// A document with unsaved changes, as a review found it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsavedDocument {
    pub path: PathBuf,
    /// Which of its project's workspaces holds it, for people.
    pub place: String,
}

/// How a project reviewed on its machine closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReviewedClose {
    /// Saving the reviewed workspaces first; it stays open when one cannot be saved.
    Save,
    /// Throwing away what the review listed.
    Discard,
}

/// Whether a remote workspace can be reached.
#[derive(Clone, Debug, PartialEq)]
pub enum Connection {
    /// Not connected yet: it connects when first shown.
    Idle,
    Connecting,
    Online,
    /// Not connected, and why.
    Offline(String),
}

/// A workspace that runs elsewhere, as the engine and its frontends hold it.
pub trait RemoteWorkspace {
    /// Its id among this engine's workspaces (not the one it has where it runs).
    fn id(&self) -> WorkspaceId;

    /// Where it runs, for people ("build-server").
    fn location(&self) -> String;

    /// What it shows now.
    fn state(&self) -> Ref<'_, dyn WorkspaceState>;

    /// Ask it to do something; the answer comes when the future is ready.
    fn send(&self, command: Command) -> Pending;

    /// Who this engine is to it: the changes this engine's frontends made say so.
    /// `None` while not connected.
    fn frontend(&self) -> Option<FrontendId>;

    fn connection(&self) -> Connection;

    /// Connect, unless connected or connecting.
    fn connect(&self);

    /// Stop showing it here; it goes on where it runs.
    fn disconnect(&self);

    /// What [`RemotePlugin::restore`] takes to bring back its project, which is as
    /// `project` says now.
    fn saved(&self, project: RemoteProjectInfo) -> Value;

    /// Run MCP tool `name` with `args` where it runs.
    fn call_tool(&self, name: String, args: Value) -> LocalFuture<anyhow::Result<Value>>;

    /// Run a tool against an explicit thread and revision without creating or
    /// retargeting the replica shown in the IDE.
    fn call_thread_tool(&self, target: ThreadTarget, name: String, args: Value) -> LocalFuture<anyhow::Result<Value>>;

    /// The workspace the thread of `target` of its project's chat works in where it
    /// runs, as the chat's host there says: a workspace of its own here, not connected
    /// yet, attached as that thread's each time it connects, while the thread still
    /// works there at that revision. Its path stays its project's.
    fn thread_workspace(&self, target: ThreadTarget) -> Rc<dyn RemoteWorkspace>;

    /// For a thread's workspace ([`Self::thread_workspace`]): the thread it is attached
    /// as from now on, whichever of the threads working there; `None` when none works
    /// there any more, so that it does not connect again.
    fn retarget(&self, target: Option<ThreadTarget>);

    /// Closed once it was closed for good where it runs, as a thread's workspace is with
    /// its thread, or is no longer kept here; it says nothing.
    fn over(&self) -> Receiver<()>;

    /// The workspaces a new thread of its project's chat can work in where it runs, as
    /// the project's plugin there offers them now.
    fn thread_choices(&self) -> LocalFuture<anyhow::Result<ThreadChoices>>;

    /// The workspace of a person's new thread of its project's chat, of the choice
    /// `choice`, checked and set up with `values` of its form where it runs.
    fn configure_thread(&self, choice: String, values: FormValues) -> LocalFuture<anyhow::Result<PreparedThread>>;

    /// Open the project at `path` of the same machine (a worktree of this one, say).
    fn open_project(&self, path: PathBuf) -> LocalFuture<anyhow::Result<RemoteProject>>;

    /// The form that changes its project, made from a form there, filled in with what
    /// it was made from.
    fn edit_form(&self) -> LocalFuture<anyhow::Result<Form>>;

    /// Change its project there to `values` of its edit form. The project opens again
    /// there with them, so this copy goes offline until it connects again.
    fn edit(&self, values: FormValues) -> LocalFuture<anyhow::Result<()>>;
}

/// What a machine's [`RemoteMachine::open_flow`] opens, as the entry of the menu that
/// started it says (a plugin's `open_label`, or `Open Folder...`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Opening {
    /// A project file of the plugin of kind `kind` of the machine it is on, picked
    /// among the files of its folders; `label` is the plugin's menu entry that asked.
    ProjectFile { kind: String, label: String },
    /// A folder.
    Folder,
    /// A folder chosen rather than opened, for whoever started the flow (the folder a
    /// chat's new thread works in).
    ChooseFolder,
}

impl Opening {
    /// The menu entry that asks for it ("Open Folder...").
    pub fn label(&self) -> &str {
        match self {
            Opening::ProjectFile { label, .. } => label,
            Opening::Folder => "Open Folder...",
            Opening::ChooseFolder => "Choose Folder...",
        }
    }

    /// Whether it is a folder, opened or chosen, rather than a project file.
    pub fn is_folder(&self) -> bool {
        matches!(self, Opening::Folder | Opening::ChooseFolder)
    }
}

/// Palette steps a plugin leads the user through, like VS Code's quick picks: each
/// answer gives the next step, until the last gives what was found.
pub trait Flow {
    /// The first step.
    fn start(&self) -> LocalFuture<FlowStep>;

    /// The step after `answer` to the step shown.
    fn answer(&self, answer: FlowAnswer) -> LocalFuture<FlowStep>;
}

/// What a [`Flow`] shows next.
pub enum FlowStep {
    /// Pick a row, or type an entry when `typed` says what typing does.
    Pick(Pick),
    /// Type a text.
    Ask(TextQuestion),
    /// The flow found what it looked for.
    Done(Found),
    /// The user chose this folder, for whoever started the flow ([`Opening::ChooseFolder`]).
    Chosen(PathBuf),
}

/// A list to pick from.
pub struct Pick {
    /// Shown in the empty query box; says what to pick.
    pub placeholder: String,
    pub items: Vec<PickItem>,
    /// The row offered for typed text, `{}` standing for it ("Connect to {}");
    /// `None` when only the rows can be chosen.
    pub typed: Option<String>,
    /// Shown while the answer is worked on ("Connecting...").
    pub working: String,
    /// What the query box starts with, to edit (the path of the folder shown); typing
    /// after it narrows the rows to those whose label has the text typed. Empty for none.
    pub query: String,
    /// Shown over the query box: what the steps are for, and what went wrong last
    /// ("Open .net Solution on workpc"); `None` for nothing.
    pub title: Option<String>,
}

/// A text a [`Flow`] asks for, in a box without a list.
pub struct TextQuestion {
    /// Shown in the empty box; says what to type.
    pub prompt: String,
    /// Shown while the answer is worked on ("Creating the folder...").
    pub working: String,
}

/// A row of a [`Pick`].
#[derive(Clone)]
pub struct PickItem {
    pub label: String,
    /// Shown dimmed after the label.
    pub detail: String,
}

impl PickItem {
    pub fn new(label: impl Into<String>, detail: impl Into<String>) -> Self {
        Self { label: label.into(), detail: detail.into() }
    }
}

/// The answer to a [`Pick`], or to a [`TextQuestion`], which is always typed.
#[derive(Clone, Debug)]
pub enum FlowAnswer {
    /// The row at this index.
    Item(usize),
    Typed(String),
}

/// The remote plugins the app knows.
#[derive(Default)]
pub struct RemotePlugins(Vec<Box<dyn RemotePlugin>>);

impl RemotePlugins {
    pub fn new(plugins: Vec<Box<dyn RemotePlugin>>) -> Self {
        Self(plugins)
    }

    pub fn iter(&self) -> impl Iterator<Item = &dyn RemotePlugin> {
        self.0.iter().map(Box::as_ref)
    }

    pub fn by_kind(&self, kind: &str) -> Option<&dyn RemotePlugin> {
        self.iter().find(|plugin| plugin.kind() == kind)
    }
}
