//! Terminal threads: threads of the chat that are a shell in its folder rather than
//! a conversation, where the user runs an agent's own CLI (`claude --remote-control`
//! to go on from the phone). The program that shows the chat keeps them and runs
//! their shells ([`TerminalThreads`]); the chat lists them among its threads and
//! shows the shell of the one open under its header.

use super::ChatView;
use super::threads::Screen;
use crate::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::{
    AnyElement, App, Context, IntoElement, ParentElement as _, Styled as _, Window, div, px,
};

/// A terminal thread, as the chat lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalThread {
    /// Unique among the chat's terminal threads.
    pub id: String,
    pub title: String,
    /// When it was made, in milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// Its shell ended with an earlier run of the program: there is nothing to show.
    pub closed: bool,
}

/// What the program that shows the chat does for its terminal threads: it keeps
/// them, and runs and draws their shells.
pub trait TerminalThreads {
    /// The chat's terminal threads.
    fn list(&self, cx: &App) -> Vec<TerminalThread>;

    /// Add a terminal thread to the chat; returns it, or `None` when it can't.
    fn add(&self, cx: &mut App) -> Option<TerminalThread>;

    /// What shows the shell of terminal thread `id`, starting it when it doesn't run.
    fn view(&self, id: &str, window: &mut Window, cx: &mut App) -> AnyElement;

    /// End the shell of terminal thread `id` and take the thread out of the chat.
    fn close(&self, id: &str, cx: &mut App);
}

impl ChatView {
    /// Have `threads` keep the chat's terminal threads: the list offers to start one.
    pub fn set_terminal_threads(&mut self, threads: std::rc::Rc<dyn TerminalThreads>) {
        self.terminal_threads = Some(threads);
    }

    /// The chat's terminal threads; none when nothing keeps them.
    pub(super) fn terminal_thread_list(&self, cx: &App) -> Vec<TerminalThread> {
        self.terminal_threads.as_ref().map(|threads| threads.list(cx)).unwrap_or_default()
    }

    /// Show terminal thread `id`, when the chat has it and it is not closed.
    pub fn open_terminal_thread(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.terminal_thread_list(cx).iter().any(|thread| thread.id == id && !thread.closed) {
            self.screen = Screen::Terminal(id.to_owned());
            cx.notify();
        }
    }

    /// The terminal thread the chat shows; `None` while it shows the list or an
    /// agent's thread.
    pub fn shown_terminal_thread(&self) -> Option<String> {
        match &self.screen {
            Screen::Terminal(id) => Some(id.clone()),
            _ => None,
        }
    }

    /// Start a terminal thread and show it.
    pub(super) fn start_terminal(&mut self, cx: &mut Context<Self>) {
        let Some(threads) = self.terminal_threads.clone() else {
            return;
        };
        let Some(thread) = threads.add(cx) else {
            return;
        };
        self.screen = Screen::Terminal(thread.id);
        cx.notify();
    }

    /// End the shell of terminal thread `id`, take it out of the chat and go back
    /// to the list.
    fn close_terminal(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(threads) = self.terminal_threads.clone() {
            threads.close(id, cx);
        }
        self.screen = Screen::Threads;
        cx.notify();
    }

    /// Terminal thread `id`: its header, with a button that closes it, over its shell.
    pub(super) fn render_terminal(
        &self,
        id: &str,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, AnyElement) {
        let title = self
            .terminal_thread_list(cx)
            .into_iter()
            .find(|thread| thread.id == id)
            .map(|thread| thread.title)
            .unwrap_or_default();
        let close = {
            use gpui_kit::component::Sizable as _;
            use gpui_kit::component::button::{Button, ButtonVariants as _};
            let id = id.to_owned();
            Button::new("close-terminal-thread")
                .icon(IconName::Archive)
                .custom(p.ghost)
                .small()
                .rounded(px(8.))
                .w(px(28.))
                .h(px(28.))
                .tooltip("Close the terminal")
                .on_click(cx.listener(move |this, _, _, cx| this.close_terminal(&id, cx)))
                .into_any_element()
        };
        let header = self.render_header(title, Some(close), p, cx);
        let shell = match &self.terminal_threads {
            Some(threads) => threads.view(id, window, cx),
            None => div().into_any_element(),
        };
        let body = div().flex_1().min_h_0().child(shell).into_any_element();
        (header, body)
    }
}
