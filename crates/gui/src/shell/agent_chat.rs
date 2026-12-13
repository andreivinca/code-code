//! A chat with coding agents in one folder of one machine, as the Lead panel and the
//! Chat panel show it: agent-chat's view (taken from Agentloft) and its store, the
//! client of agent-chat's host on that machine.

use std::path::Path;

use agent_chat_ui::chat::ChatView;
use agent_chat_ui::store::{AppStore, Open, StoreEvent};
use agent_chat_ui::windows;
use code_code_chat::link::Opener;
use code_code_chat::runtime;
use code_code_chat::threads::DEFAULT_AGENT;
use gpui_kit::*;
use loft_protocol::HarnessId;

use super::Shell;

/// A chat whose agents work in `dir` on `machine`.
pub(super) struct AgentChat {
    /// The folder the agents work in, on the machine.
    dir: String,
    store: Entity<AppStore>,
    view: Entity<ChatView>,
    _events: Subscription,
}

impl AgentChat {
    /// The chat of folder `dir` on `machine` (this one for `None`), on the folder's
    /// thread that changed last, shown in `window`; the files it names open in the
    /// projects of that machine through `shell`.
    pub(super) fn open<T: 'static>(
        opener: &Opener,
        shell: WeakEntity<Shell>,
        machine: Option<String>,
        dir: String,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> Self {
        let place = opener.place(machine.clone());
        let open = Open::Latest { dir: dir.clone(), harness: HarnessId(DEFAULT_AGENT.to_string()) };
        let store = cx.new(|cx| AppStore::new(runtime::handle(), place, open, cx));
        let view = cx.new(|cx| ChatView::new(store.clone(), window, cx));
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
        Self { dir, store, view, _events: events }
    }

    pub(super) fn view(&self) -> &Entity<ChatView> {
        &self.view
    }

    /// Start a new thread in its folder.
    pub(super) fn new_thread(&self, cx: &mut App) {
        let open = Open::New { dir: self.dir.clone(), harness: HarnessId(DEFAULT_AGENT.to_string()) };
        self.store.update(cx, |store, cx| store.open_thread(open, cx));
    }
}
