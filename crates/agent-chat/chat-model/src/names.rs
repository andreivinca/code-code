// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf: crates/loft-ui/src/workspace.rs, its names.
//! What agents, their models and their permission modes are called.

use loft_protocol::HarnessId;

/// GitHub Copilot's harness id, as the host registers it
/// (`agent_chat_core::copilot::ID`).
pub const COPILOT: &str = "copilot";

pub fn harness_name(h: &HarnessId) -> &'static str {
    match h.as_str() {
        HarnessId::CLAUDE => "Claude",
        HarnessId::CODEX => "Codex",
        HarnessId::OPENCODE => "OpenCode",
        HarnessId::ANTIGRAVITY => "Antigravity",
        HarnessId::KIRO => "Kiro",
        COPILOT => "Copilot",
        HarnessId::FAKE => "Echo",
        _ => "Agent",
    }
}

/// Capitalize the first Unicode scalar in a model name.
fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// What the reasoning effort `effort` is called.
pub fn effort_label(effort: &str) -> &str {
    match effort {
        "none" => "None",
        "minimal" => "Minimal",
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "xhigh" => "Extra high",
        "max" => "Max",
        "ultra" => "Ultra",
        other => other,
    }
}

pub fn pretty_model(id: &str) -> String {
    // Provider-qualified ids (ACP agents): `opencode/iceman-free` → `iceman-free`.
    if let Some((_, name)) = id.rsplit_once('/') {
        return name.to_owned();
    }
    if let Some(rest) = id.strip_prefix("gpt-") {
        // gpt-5.1-codex → GPT-5.1 Codex
        let mut parts = rest.split('-');
        let version = parts.next().unwrap_or_default();
        let tail: Vec<String> = parts.map(capitalize).collect();
        return format!("GPT-{version} {}", tail.join(" "))
            .trim()
            .to_owned();
    }
    let rest = id.strip_prefix("claude-").unwrap_or(id);
    let mut parts = rest.split('-');
    let Some(family) = parts.next().filter(|part| !part.is_empty()) else {
        return id.to_owned();
    };
    let version: Vec<&str> = parts.take_while(|s| s.len() <= 2).collect();
    let mut name = capitalize(family);
    if !version.is_empty() {
        name.push(' ');
        name.push_str(&version.join("."));
    }
    name
}

/// What a thread's permission mode is called.
pub fn mode_label(mode: Option<loft_protocol::PermissionMode>) -> &'static str {
    use loft_protocol::PermissionMode::*;
    match mode {
        None => "Default permissions",
        Some(ReadOnly) => "Read-only (plan)",
        Some(AskAll) => "Ask before acting",
        Some(AcceptEdits) => "Auto-accept edits",
        Some(Auto) => "Auto",
        Some(FullAccess) => "Full access",
    }
}

#[cfg(test)]
mod tests {
    use super::{effort_label, pretty_model};

    #[test]
    fn model_labels_accept_empty_and_unicode_names_from_agents() {
        assert_eq!(pretty_model(""), "");
        assert_eq!(pretty_model("claude-"), "claude-");
        assert_eq!(pretty_model("écho-2"), "Écho 2");
        assert_eq!(pretty_model("claude-sonnet-4-5-20250929"), "Sonnet 4.5");
        assert_eq!(pretty_model("gpt-5.1-codex"), "GPT-5.1 Codex");
        assert_eq!(pretty_model("provider/模型"), "模型");
    }

    #[test]
    fn effort_labels() {
        assert_eq!(effort_label("xhigh"), "Extra high");
        assert_eq!(effort_label("turbo"), "turbo");
    }
}
