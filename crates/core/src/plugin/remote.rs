//! Remote plugins: projects that run somewhere else (another machine's code-code,
//! say) and are shown and driven here like this machine's own.
//!
//! A [`RemotePlugin`] owns the whole integration: the Add Project entry and the
//! palette steps that find a project ([`Flow`]), the connection, and bringing its
//! projects back after a restart. What it hands the engine is a [`RemoteWorkspace`]:
//! read as a [`WorkspaceState`], changed with [`Command`]s, like a local workspace.
//! A plugin may also serve this engine's projects to others ([`RemotePlugin::serve`]).

use std::cell::Ref;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use smol::channel::Receiver;

use crate::Ide;
use crate::events::{Events, FrontendId, WorkspaceId};
use crate::runtime::Model;
use crate::workspace::{Command, Pending, WorkspaceState};

/// A future of the engine's thread.
pub type LocalFuture<T> = Pin<Box<dyn Future<Output = T>>>;

/// A kind of remote project: how to find one, reach it, and bring it back after a restart.
pub trait RemotePlugin {
    /// What saved projects of this plugin are filed under.
    fn kind(&self) -> &'static str;

    /// The Add Project menu entry that starts [`Self::add_flow`].
    fn add_label(&self) -> &'static str;

    /// The palette steps that find a project and connect to it.
    fn add_flow(&self, events: &Events) -> Box<dyn Flow>;

    /// A project as [`RemoteWorkspace::saved`] described it, not connected yet.
    fn restore(&self, saved: &Value, events: &Events) -> anyhow::Result<RemoteProject>;

    /// What the plugin keeps beyond its projects, saved with the app's state;
    /// `Null` for nothing.
    fn state(&self) -> Value {
        Value::Null
    }

    /// Take back what [`Self::state`] gave when the app last ran.
    fn restore_state(&self, _state: &Value) {}

    /// The projects the plugin finds on its own, for the engine to list without
    /// showing them: the new projects of a machine whose whole list is listed here,
    /// say. Asked once, when the engine starts.
    fn found(&self) -> Option<Receiver<RemoteProject>> {
        None
    }

    /// What `tools/list` says of the plugin's MCP tools.
    fn agent_tools(&self) -> Vec<Value> {
        Vec::new()
    }

    /// Run MCP tool `name` of [`Self::agent_tools`].
    fn call_agent_tool(&self, name: &str, _args: Value, _events: &Events) -> LocalFuture<anyhow::Result<AgentToolReply>> {
        let name = name.to_string();
        Box::pin(async move { anyhow::bail!("Unknown tool: {name}") })
    }

    /// Let others reach this engine's projects as this plugin's remote projects;
    /// `tools` runs the MCP tools they call. Called once, when the app starts.
    fn serve(&self, _ide: &Model<Ide>, _tools: Rc<dyn AgentTools>) -> anyhow::Result<()> {
        Ok(())
    }
}

/// What runs this engine's MCP tools, for those a remote plugin serves.
pub trait AgentTools {
    fn call(&self, name: String, args: Value) -> LocalFuture<Result<Value, String>>;
}

/// A plugin's answer to an MCP tool call.
pub struct AgentToolReply {
    pub value: Value,
    /// The projects the call found, for the engine to add to its list; the first is shown.
    pub add: Vec<RemoteProject>,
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

    /// What [`RemotePlugin::restore`] takes to bring it back.
    fn saved(&self) -> Value;

    /// Run MCP tool `name` with `args` where it runs.
    fn call_tool(&self, name: String, args: Value) -> LocalFuture<anyhow::Result<Value>>;

    /// Open the project at `path` of the same machine (a worktree of this one, say).
    fn open_project(&self, path: PathBuf) -> LocalFuture<anyhow::Result<RemoteProject>>;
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
    /// The flow found projects, to add to the list; the first is shown.
    Done(Vec<RemoteProject>),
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

/// The answer to a [`Pick`].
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

    /// The plugin whose MCP tool is called `name`.
    pub fn with_tool(&self, name: &str) -> Option<&dyn RemotePlugin> {
        self.iter().find(|plugin| plugin.agent_tools().iter().any(|tool| tool["name"] == name))
    }
}
