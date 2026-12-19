//! The tools a window adds for its own layout: which of its panels it shows, and the
//! tab a panel shows. Another frontend may lay itself out otherwise and have none of
//! them, and `code-code serve` has no window at all; so the window that serves MCP
//! hands its tools to the server, which lists them as UI tools. They act on this
//! machine's window, whatever project a call names.

use serde_json::Value;

use crate::ToolArgs;

/// The tools of the window that serves MCP, run on the engine's thread.
pub trait WindowTools {
    /// What `tools/list` says of each tool: its name, title, description and input schema.
    fn definitions(&self) -> Vec<Value>;

    /// Run the tool called `name`.
    fn call<'a>(&'a self, name: &'a str, args: &'a ToolArgs) -> std::pin::Pin<Box<dyn Future<Output = anyhow::Result<Value>> + 'a>>;
}
