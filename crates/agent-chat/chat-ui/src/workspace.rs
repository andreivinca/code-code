// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf: crates/loft-ui/src/workspace.rs, its parts the chat's rows, keys and composer use.
//! What the conversation needs from Agentloft's workspace window: the
//! actions its shortcuts send, the names of agents and models, and the
//! queued message being dragged.

pub use agent_chat_model::names::{COPILOT, harness_name};
pub(crate) use agent_chat_model::names::{effort_label, mode_label, pretty_model};

use crate::theme::Palette;
use gpui_kit::{
    Context, IntoElement, ParentElement as _, Render, Styled as _, Window, actions, div, px,
};
use loft_protocol::ThreadId;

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
