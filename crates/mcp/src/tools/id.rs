//! Which tool a call is for: one of the server's, a plugin's or the window's.

use super::{Feature, PluginTool, Scope, Tool};

/// Which tool a call is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolId {
    Server(Tool),
    /// A plugin's tool, for the projects of its `kind`.
    Plugin { kind: String, name: String },
    /// A tool of the remote plugin of `kind`.
    Remote { kind: String, name: String },
    /// A tool of a window attached to the engine ([`crate::window`]).
    Window(String),
}

impl ToolId {
    /// The server's tool called `name`, else the plugin tool of `plugin_tools` called so.
    pub(crate) fn find(name: &str, plugin_tools: &[PluginTool]) -> Option<ToolId> {
        Tool::from_name(name).map(ToolId::Server).or_else(|| plugin_tools.iter().find(|tool| tool.id.name() == name).map(|tool| tool.id.clone()))
    }

    pub fn name(&self) -> &str {
        match self {
            ToolId::Server(tool) => tool.name(),
            ToolId::Plugin { name, .. } | ToolId::Remote { name, .. } | ToolId::Window(name) => name,
        }
    }

    /// Whether the tool is one projects of `kind` take: any but another kind's plugin tool.
    pub(crate) fn is_for(&self, kind: &str) -> bool {
        match self {
            ToolId::Plugin { kind: of, .. } => of == kind,
            ToolId::Server(_) | ToolId::Remote { .. } | ToolId::Window(_) => true,
        }
    }

    /// Whether a call naming a `machine` runs there; see [`Tool::runs_on_machine`].
    pub(crate) fn runs_on_machine(&self) -> bool {
        match self {
            ToolId::Server(tool) => tool.runs_on_machine(),
            ToolId::Plugin { .. } => true,
            ToolId::Remote { .. } | ToolId::Window(_) => false,
        }
    }

    /// What a project needs for the tool to act on it; see [`Tool::needs`].
    pub(crate) fn needs(&self) -> Option<Feature> {
        match self {
            ToolId::Server(tool) => tool.needs(),
            ToolId::Plugin { .. } | ToolId::Remote { .. } | ToolId::Window(_) => None,
        }
    }

    /// What the call acts on; see [`Tool::scope`].
    pub(crate) fn scope(&self) -> Scope {
        match self {
            ToolId::Server(tool) => tool.scope(),
            ToolId::Plugin { .. } => Scope::Workspace,
            ToolId::Remote { .. } | ToolId::Window(_) => Scope::Global,
        }
    }
}
