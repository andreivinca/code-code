//! A chat with coding agents in one folder of one machine, as the Lead panel and the
//! Chat panel show it: agent-chat's view (taken from Agentloft), which starts where it
//! was left last time (its list of threads, or a thread), and its store, the client of
//! agent-chat's host on that machine.

use std::path::Path;

use agent_chat_ui::chat::ChatView;
use agent_chat_ui::store::{AppStore, Open, StoreEvent};
use agent_chat_ui::windows;
use code_code_chat::link::Opener;
use code_code_chat::runtime;
use code_code_chat::threads::DEFAULT_AGENT;
use code_code_core::state::SharedState;
use gpui_kit::*;
use loft_protocol::{HarnessId, ThreadId};

use super::Shell;
use crate::theme;
use crate::ui::rem_size::{WithRemSize, with_rem_size};

/// A chat whose agents work in a folder of a machine.
pub(super) struct AgentChat {
    view: Entity<ChatView>,
    _events: Subscription,
    /// Remembers the thread shown whenever it changes.
    _shown: Subscription,
}

impl AgentChat {
    /// The chat of folder `dir` on `machine` (this one for `None`), shown in `window`
    /// on the thread it showed last as `state` remembers it, else on its list of
    /// threads, where a new thread starts in `dir`; the files it names open in the
    /// projects of that machine through `shell`.
    pub(super) fn open<T: 'static>(
        opener: &Opener,
        shell: WeakEntity<Shell>,
        state: SharedState,
        machine: Option<String>,
        dir: String,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> Self {
        let place = opener.place(machine.clone());
        let last = state.borrow().chat_thread(machine.as_deref(), &dir);
        let open = Open::List { dir: dir.clone(), harness: HarnessId(DEFAULT_AGENT.to_string()) };
        let store = cx.new(|cx| AppStore::new(runtime::handle(), place, open, cx));
        let view = cx.new(|cx| ChatView::new(store.clone(), true, window, cx));
        if let Some(thread) = last {
            view.update(cx, |view, cx| view.open_listed(ThreadId(thread), cx));
        }
        let shown = Self::remember_shown(&view, state, machine.clone(), dir, cx);
        windows::embed(window.window_handle(), &store, cx);
        let events = cx.subscribe_in(&store, window, move |_, store, event: &StoreEvent, window, cx| {
            let StoreEvent::OpenFile { thread_id, rel_path } = event else {
                return;
            };
            let Some(cwd) = store.read(cx).thread_cwd(thread_id, cx) else {
                return;
            };
            let path = Path::new(&cwd).join(rel_path);
            let _ = shell.update(cx, |shell, cx| shell.open_chat_file(machine.as_deref(), path, window, cx));
        });
        Self { view, _events: events, _shown: shown }
    }

    /// Keep in `state` the thread `view` shows, the chat of folder `dir` on `machine`,
    /// each time it changes; saved with the next state write.
    fn remember_shown<T: 'static>(view: &Entity<ChatView>, state: SharedState, machine: Option<String>, dir: String, cx: &mut Context<T>) -> Subscription {
        let mut remembered = view.read(cx).shown_thread(cx);
        cx.observe(view, move |_, view, cx| {
            let shown = view.read(cx).shown_thread(cx);
            if shown != remembered {
                state.borrow_mut().set_chat_thread(machine.as_deref(), &dir, shown.as_ref().map(|thread| thread.0.clone()));
                remembered = shown;
            }
        })
    }

    /// The chat as the panels show it, at the chats' size.
    pub(super) fn element(&self) -> WithRemSize {
        with_rem_size(theme::CHAT_REM_SIZE, self.view.clone())
    }

    /// Put what `end` makes at the end of the chat's top row, beside the thread's title.
    pub(super) fn set_header_end(&self, cx: &mut App, end: impl Fn(&mut App) -> AnyElement + 'static) {
        self.view.update(cx, |view, _| view.set_header_end(end));
    }

    /// Open the thread `thread` of its folder, leaving the list.
    pub(super) fn open_thread(&self, thread: String, cx: &mut App) {
        self.view.update(cx, |view, cx| view.open_listed(ThreadId(thread), cx));
    }
}
