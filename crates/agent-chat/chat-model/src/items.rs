//! What the steps of a conversation are.

use loft_protocol::{Item, ItemBody, ItemStatus, ToolKind};

/// What starts every message an agent gets from code-code itself.
pub const FROM_CODE_CODE: &str = "[code-code, not the user]";

/// Whether a message an agent got, `text`, is somebody's, whose checks say how far it is,
/// rather than one code-code wrote by itself.
pub fn is_written(text: &str) -> bool {
    !text.starts_with(FROM_CODE_CODE)
}

/// Whether a subagent was launched in the background: its call returned at
/// once with a receipt, and it works on by itself.
pub fn in_background(item: &Item) -> bool {
    matches!(&item.body, ItemBody::ToolCall { output: Some(out), .. }
        if out.trim_start().starts_with("Async agent launched"))
}

/// Left out of timelines: Claude's internal deferred-tool loading, and a
/// finished thought with nothing to show (just a blank row).
pub fn is_noise(item: &Item) -> bool {
    match &item.body {
        ItemBody::ToolCall { tool, .. } => tool == "ToolSearch",
        ItemBody::Reasoning { text } => {
            text.trim().is_empty() && item.status != ItemStatus::InProgress
        }
        _ => false,
    }
}

/// "1m 58s", "12s", "1h 4m".
pub fn human_duration(ms: i64) -> String {
    let secs = (ms.max(0) / 1000) as u64;
    match secs {
        0..60 => format!("{secs}s"),
        60..3600 => format!("{}m {}s", secs / 60, secs % 60),
        _ => format!("{}h {}m", secs / 3600, (secs % 3600) / 60),
    }
}

/// "Ran 2 commands, read 3 files" for a run of tool calls.
pub fn summarize(items: &[&Item]) -> String {
    let mut counts: Vec<(ToolKind, usize)> = Vec::new();
    for item in items {
        if let ItemBody::ToolCall { tool_kind, .. } = &item.body {
            match counts.iter_mut().find(|(k, _)| k == tool_kind) {
                Some((_, n)) => *n += 1,
                None => counts.push((*tool_kind, 1)),
            }
        }
    }
    let phrase = |kind: ToolKind, n: usize| -> String {
        let (verb, one, many) = match kind {
            ToolKind::Command => ("ran", "command", "commands"),
            ToolKind::FileChange => ("edited", "file", "files"),
            ToolKind::FileRead => ("read", "file", "files"),
            ToolKind::Search => ("ran", "search", "searches"),
            ToolKind::WebFetch => ("fetched", "page", "pages"),
            ToolKind::Mcp => ("called", "MCP tool", "MCP tools"),
            ToolKind::Subagent => ("ran", "agent", "agents"),
            ToolKind::Todo => ("updated", "todo list", "todo lists"),
            ToolKind::Other => ("used", "tool", "tools"),
        };
        format!("{verb} {n} {}", if n == 1 { one } else { many })
    };
    let text = counts
        .iter()
        .map(|(k, n)| phrase(*k, *n))
        .collect::<Vec<_>>()
        .join(", ");
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => text,
    }
}

/// Short display name for a tool (`mcp__server__tool` → `server·tool`).
pub fn tool_label(tool: &str) -> String {
    match tool.strip_prefix("mcp__") {
        Some(rest) => rest.replacen("__", "·", 1),
        None => tool.to_owned(),
    }
}

/// Show paths inside the thread's working directory relative to it.
pub fn relative_to(text: &str, cwd: &str) -> String {
    let prefix = format!("{}/", cwd.trim_end_matches('/'));
    let mut out = text.replace(&prefix, "");
    // macOS canonical paths: /private/tmp ↔ /tmp, /private/var ↔ /var.
    if let Some(short) = prefix.strip_prefix("/private") {
        out = out.replace(short, "");
    }
    out
}

/// `n` as briefly as it reads: `12.3k`.
pub fn compact_count(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{:.1}k", n as f64 / 1_000.0),
        _ => format!("{:.1}M", n as f64 / 1_000_000.0),
    }
}
