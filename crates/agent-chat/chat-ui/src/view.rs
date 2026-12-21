// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 2413b70: crates/loft-ui/src/view.rs, only `is_view`: the chat doesn't draw agents' views (they need the browser), it shows them as the tool calls they are.
//! Views an agent draws in the chat (`show_ui`, ADR-0018).

use loft_protocol::{Item, ItemBody, ItemStatus};

/// Whether a timeline item is a view: a `show_ui` call that went through
/// (or is still being written). One that was turned down stays an ordinary
/// failed tool line, so what the agent got wrong can be read.
pub(crate) fn is_view(item: &Item) -> bool {
    matches!(&item.body, ItemBody::ToolCall { tool, title, is_error, .. }
        if (loft_view::is_tool(tool)
            || crate::store::agentloft_mcp_op(tool, title) == Some(loft_view::TOOL))
            && !is_error
            && matches!(item.status, ItemStatus::InProgress | ItemStatus::Completed))
}
