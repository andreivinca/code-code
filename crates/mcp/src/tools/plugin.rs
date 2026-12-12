//! The tools the app's plugins add to the server's.

use serde_json::Value;

use super::ToolId;
use super::schema::project;

/// A tool a plugin adds: a project plugin, for its kind of project, or a remote plugin.
#[derive(Clone)]
pub struct PluginTool {
    /// Which tool a call for it is for: [`ToolId::Plugin`] or [`ToolId::Remote`], with its plugin's kind.
    pub id: ToolId,
    /// What `tools/list` says of it; a project plugin's tool takes the `project` argument every tool takes.
    pub definition: Value,
}

impl PluginTool {
    /// A tool of the project plugin for projects of `kind`.
    pub fn project(kind: &str, mut definition: Value) -> Self {
        if let Some(properties) = definition.pointer_mut("/inputSchema/properties").and_then(Value::as_object_mut) {
            properties.insert("project".into(), project());
        }
        let id = ToolId::Plugin { kind: kind.to_string(), name: name_of(&definition) };
        Self { id, definition }
    }

    /// A tool of the remote plugin of `kind`.
    pub fn remote(kind: &str, definition: Value) -> Self {
        let id = ToolId::Remote { kind: kind.to_string(), name: name_of(&definition) };
        Self { id, definition }
    }
}

/// The name `definition` gives its tool.
fn name_of(definition: &Value) -> String {
    definition["name"].as_str().unwrap_or_default().to_string()
}
