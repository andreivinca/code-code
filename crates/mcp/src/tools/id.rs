//! Which tool a call is for: one of the server's, a plugin's or the window's.

use super::{PluginTool, Tool};

/// Which tool a call is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolId {
    Server(Tool),
    /// A plugin's tool, for the projects of its `kind`.
    Plugin { kind: String, name: String },
    /// A tool of the remote plugin of `kind`.
    Remote { kind: String, name: String },
    /// A tool of the window that serves MCP ([`crate::WindowTools`]).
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

    /// Whether the call acts on one project; see [`Tool::acts_on_project`].
    pub(crate) fn acts_on_project(&self) -> bool {
        match self {
            ToolId::Server(tool) => tool.acts_on_project(),
            ToolId::Plugin { .. } => true,
            ToolId::Remote { .. } | ToolId::Window(_) => false,
        }
    }
}
