//! MCP (Model Context Protocol) server, so coding agents can drive code-code: list projects,
//! build and read the errors, start/stop the startup projects, read terminal output, open files.
//!
//! The server speaks Streamable HTTP on `http://127.0.0.1:<port>/mcp` (JSON responses, no SSE).
//! `code-code --mcp-stdio` is a stdio bridge to it, for clients that launch MCP servers as commands.
//! Protocol messages are answered on the server thread; tool calls run on the UI thread
//! (see `Shell::run_tool`) and answer through `ToolCall::reply`.

mod bridge;
mod protocol;
mod server;
mod tools;

pub use bridge::stdio_bridge;
pub use protocol::ToolCall;
pub use server::serve;
pub use tools::{Tool, ToolArgs};

pub const DEFAULT_PORT: u16 = 47811;

/// The address agents connect to.
pub fn local_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/mcp")
}
