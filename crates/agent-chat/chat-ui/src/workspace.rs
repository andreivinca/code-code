// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf: crates/loft-ui/src/workspace.rs, its parts the chat's rows, keys and composer use.
//! What the conversation needs from Agentloft's workspace window: the
//! actions its shortcuts send, the names of agents and models, and the
//! queued message being dragged.

use crate::theme::Palette;
use gpui_kit::{
    Context, IntoElement, ParentElement as _, Render, Styled as _, Window, actions, div, px,
};
use loft_protocol::{HarnessId, ThreadId};

actions!(
    agentloft,
    [
        Interrupt,
        ApproveOnce,
        ApproveSession,
        DenyRequest,
        SteerMessage,
        ShowActiveThreads,
        /// Find text in the conversation (`chat/find.rs`).
        FindInThread
    ]
);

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

pub(crate) fn pretty_model(id: &str) -> String {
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

/// A queued message being dragged to a new place in line.
#[derive(Clone)]
pub(crate) struct DraggedQueued {
    pub(crate) thread_id: ThreadId,
    pub(crate) id: u64,
    pub(crate) text: String,
}

impl Render for DraggedQueued {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        div()
            .max_w(px(320.))
            .px_3()
            .py_1p5()
            .rounded(px(12.))
            .bg(p.elevated)
            .border_1()
            .border_dashed()
            .border_color(p.accent.opacity(0.6))
            .shadow_lg()
            .text_sm()
            .text_color(p.muted_foreground)
            .child(div().truncate().child(self.text.clone()))
    }
}

/// Messages waiting for the current turn to end, each removable.
pub(crate) fn mode_label(mode: Option<loft_protocol::PermissionMode>) -> &'static str {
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

/// [`tilde`] for a path string.
pub(crate) fn tilde_path_str(path: &str) -> String {
    tilde(path)
}

/// `/Users/me/x` → `~/x`. The home is that of the machine the path is on
/// (the daemon's, in a browser).
fn tilde(path: &str) -> String {
    let home = crate::host::user_home();
    // No real home known: nothing to shorten.
    if home.parent().is_none() {
        return path.to_owned();
    }
    match std::path::Path::new(path).strip_prefix(&home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::pretty_model;

    #[test]
    fn model_labels_accept_empty_and_unicode_names_from_agents() {
        assert_eq!(pretty_model(""), "");
        assert_eq!(pretty_model("claude-"), "claude-");
        assert_eq!(pretty_model("écho-2"), "Écho 2");
        assert_eq!(pretty_model("claude-sonnet-4-5-20250929"), "Sonnet 4.5");
        assert_eq!(pretty_model("gpt-5.1-codex"), "GPT-5.1 Codex");
        assert_eq!(pretty_model("provider/模型"), "模型");
    }
}
