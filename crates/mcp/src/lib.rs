//! MCP (Model Context Protocol) server, so coding agents can drive code-code: list projects,
//! build and read the errors, start/stop the startup projects, read terminal output, open files.
//!
//! The server speaks Streamable HTTP on `http://127.0.0.1:<port>/mcp` (JSON responses, no SSE).
//! `code-code --mcp-stdio` is a stdio bridge to it, for clients that launch MCP servers as commands.
//! Protocol messages are answered on the server thread; tool calls run on the engine's thread
//! (see `handlers`) and answer through `ToolCall::reply`. It works the same whether a window
//! shows the engine or nothing does.

mod bridge;
mod handlers;
mod protocol;
mod reports;
mod server;
mod tools;

use code_code_core::Ide;
use code_code_core::runtime::{self, Model};
use smol::channel::unbounded;

pub use bridge::stdio_bridge;
pub use protocol::{ToolCall, ToolId};
pub use tools::{Tool, ToolArgs};

use protocol::Router;
use tools::PluginTool;

/// The address agents connect to.
pub fn local_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/mcp")
}

/// Serve MCP on localhost; tool calls run against `ide` on the engine's thread, each
/// as a task of its own so a call that waits (for a build, say) holds up no other.
/// Fails when the port is taken (e.g. by another code-code).
pub fn serve(ide: &Model<Ide>, port: u16) -> Result<(), String> {
    let (calls, incoming) = unbounded::<ToolCall>();
    let plugin_tools = ide.read().plugins().agent_tools().into_iter().map(|(kind, definition)| PluginTool::new(kind, definition)).collect();
    server::serve(port, Router::new(calls, plugin_tools)).map_err(|e| format!("MCP server not started: port {port} is unavailable ({e})"))?;
    let ide = ide.downgrade();
    runtime::spawn(async move {
        while let Ok(call) = incoming.recv().await {
            let Some(ide) = ide.upgrade() else {
                break;
            };
            runtime::spawn(handlers::run(ide, call)).detach();
        }
    })
    .detach();
    Ok(())
}
