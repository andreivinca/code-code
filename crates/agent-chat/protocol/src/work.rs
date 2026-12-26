//! What of a thread's work the chat lists besides its conversation, in the Artifacts
//! button of its header: the subagents it started, the artifacts it published with
//! code-code's `publish_artifact` MCP tool and the images its replies show. A long thread's outline carries those of
//! the turns it leaves out ([`crate::TurnOutline::work`]), so the button lists them
//! all. code-code's own, not Agentloft's.

use crate::{Item, ItemBody, ToolKind, image_file, markdown_images};

/// Whether `item` is work the Artifacts button lists: a subagent's call, a call of
/// code-code's `publish_artifact`, or a reply that shows an image of a file.
pub fn is_work(item: &Item) -> bool {
    match &item.body {
        ItemBody::ToolCall { tool_kind, tool, title, .. } => *tool_kind == ToolKind::Subagent || code_code_op(tool, title) == Some("publish_artifact"),
        ItemBody::AssistantMessage { text } => markdown_images(text).iter().any(|image| image_file(image.src).is_some()),
        _ => false,
    }
}

/// The operation of a call of one of code-code's MCP tools, however the agent names it
/// (`mcp__code-code__publish_artifact`, `mcp_code-code_publish_artifact`).
pub fn code_code_op<'a>(tool: &'a str, title: &'a str) -> Option<&'a str> {
    if let Some((_, op)) = tool.split_once("code-code__") {
        return Some(op);
    }
    if let Some(op) = tool.strip_prefix("mcp_code-code_") {
        return Some(op);
    }
    (tool == "Other").then(|| title.strip_prefix("@code-code/")).flatten()
}

#[cfg(test)]
mod tests {
    use super::code_code_op;

    #[test]
    fn every_agent_names_code_codes_tools_its_own_way() {
        assert_eq!(code_code_op("mcp__code-code__publish_artifact", ""), Some("publish_artifact"));
        assert_eq!(code_code_op("mcp_code-code_publish_artifact", ""), Some("publish_artifact"));
        assert_eq!(code_code_op("Other", "@code-code/publish_artifact"), Some("publish_artifact"));
        assert_eq!(code_code_op("mcp__agentloft__spawn_thread", ""), None);
    }
}
