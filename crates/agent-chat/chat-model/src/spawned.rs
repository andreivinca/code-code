// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 2413b70: crates/loft-ui/src/store.rs, and changed: code-code's `send_chat_message` starts threads too.

//! The tool calls by which an agent starts another thread.

use loft_protocol::ThreadId;

/// The operation name when a tool call is one of Agentloft's own MCP tools
/// (e.g. `mcp__agentloft__spawn_thread` → `Some("spawn_thread")`), including
/// legacy Kiro (`Other` / `@agentloft/<op>`) and Antigravity
/// (`Mcp_agentloft_<op>`) items recorded before ACP normalized them.
pub fn agentloft_mcp_op<'a>(tool: &'a str, title: &'a str) -> Option<&'a str> {
    let valid = |op: &'a str| (!op.is_empty() && !op.contains(' ')).then_some(op);
    if let Some((_, op)) = tool.split_once("agentloft__") {
        return valid(op);
    }
    if let Some(op) = tool
        .strip_prefix("mcp_agentloft_")
        .or_else(|| tool.strip_prefix("Mcp_agentloft_"))
    {
        return valid(op);
    }
    if tool == "Other"
        && let Some(op) = title.strip_prefix("@agentloft/")
    {
        return valid(op);
    }
    None
}

/// Whether a tool call is Agentloft's `spawn_thread` MCP tool.
fn is_spawn_thread(tool: &str, title: &str) -> bool {
    agentloft_mcp_op(tool, title) == Some("spawn_thread")
}

/// Whether a tool call starts another thread: Agentloft's `spawn_thread`, or
/// code-code's `send_chat_message` for a new thread.
pub fn starts_thread(tool: &str, title: &str, input: &serde_json::Value) -> bool {
    is_spawn_thread(tool, title)
        || (loft_protocol::code_code_op(tool, title) == Some("send_chat_message")
            && input.get("new_thread").and_then(serde_json::Value::as_bool) == Some(true))
}

/// The thread id in a `spawn_thread` result (its JSON, or the text around it).
pub fn spawned_thread_id(output: &str) -> Option<ThreadId> {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(output)
        && let Some(id) = v.get("thread_id").and_then(|v| v.as_str())
    {
        return Some(ThreadId(id.to_owned()));
    }
    let at = output.find("\"thread_id\"")?;
    let rest = &output[at + 11..];
    let start = rest.find('"')? + 1;
    let len = rest[start..].find('"')?;
    Some(ThreadId(rest[start..start + len].to_owned()))
}
