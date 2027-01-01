//! A chat with coding agents in one folder of one machine, as the Lead panel and the Chat
//! panel show it. It starts where it was left last time. A project's chat has its project
//! show the workspace of the thread it shows.

use agent_chat_model::closing::ClosingThreads;
use agent_chat_model::outbox::Outbox;
use agent_chat_model::scope::{ChatScope, CreationState};
use agent_chat_tui::{Chat, ChatDefaults, Kept, News, Store};
use code_code_chat::bindings::{self, Proposal};
use code_code_chat::kept::KeptChat;
use code_code_chat::shown::ShownThread;
use code_code_chat::threads::DEFAULT_AGENT;
use code_code_core::Ide;
use code_code_core::ide::ChatSelection;
use code_code_core::runtime::{self, Model, Task};
use loft_protocol::{HarnessId, ThreadId};
use smol::channel::Sender;
use tokio::sync::mpsc::UnboundedReceiver;

use super::{ChatOf, Feed, Opening};
use crate::app::Message;

pub struct AgentChat {
    pub chat: Chat,
    kept: KeptChat,
    /// The thread remembered as the one shown last.
    remembered: Option<ThreadId>,
    /// Brings what the host says; `None` until it is there.
    feed: Option<Feed>,
    /// Finds out how the project's new threads are made; dropped, it stops.
    proposal: Option<Task<()>>,
}

impl AgentChat {
    /// The chat of `opening`, whose host is at `place`, on the thread it showed last, and
    /// what it is to take. It leaves out the threads `closing`, and keeps in
    /// `outbox` what its host has not confirmed.
    pub(super) fn connect(opening: Opening, place: agent_chat_tui::Where, closing: ClosingThreads, outbox: Outbox) -> (Self, UnboundedReceiver<News>) {
        let Opening { scope, kept, dir, .. } = opening;
        let of_project = matches!(scope, ChatScope::Project { .. });
        let elsewhere = kept.clone();
        let keeps = Kept { active: Box::new(kept.clone()), choices: Box::new(kept.clone()), elsewhere: Box::new(move || elsewhere.elsewhere()), closing, outbox };
        let defaults = ChatDefaults { dir, harness: HarnessId(DEFAULT_AGENT.to_string()) };
        let (mut store, news) = Store::new(code_code_chat::runtime::handle(), place, defaults, scope, keeps);
        if of_project {
            store.coordinate_selection();
        }
        let remembered = kept.thread();
        if let Some(thread) = &remembered {
            store.select_thread(thread.clone());
        }
        let mut chat = Chat::new(store);
        if of_project {
            chat.move_switch_elsewhere();
        }
        (Self { chat, kept, remembered, feed: None, proposal: None }, news)
    }

    pub(super) fn fed_by(mut self, feed: Feed) -> Self {
        self.feed = Some(feed);
        self
    }

    pub(super) fn is_fed_by(&self, feed: u64) -> bool {
        self.feed.as_ref().is_some_and(|own| own.id == feed)
    }

    /// Remember the thread shown as the last one, when it is another one.
    pub(super) fn remember_shown(&mut self) {
        let shown = self.chat.store.selected();
        // Until the host's threads come, the one asked for does not show yet.
        if shown != self.remembered.as_ref() && self.chat.store.knows_threads() {
            self.kept.set_thread(shown);
            self.remembered = shown.cloned();
        }
    }

    /// Do what the engine asks of the chat of the project shown.
    pub(super) fn select(&mut self, selection: ChatSelection) {
        let store = &mut self.chat.store;
        match selection {
            ChatSelection::Open(id) => store.select_thread(ThreadId(id)),
            ChatSelection::Resume(last) => store.resume_project(last.map(ThreadId)),
            ChatSelection::Reveal(id) => store.reveal_presented(ThreadId(id)),
            ChatSelection::Original => self.leave_own_workspace(),
        }
    }

    /// The project shows its original workspace: a thread that works elsewhere, or may,
    /// shows no longer.
    fn leave_own_workspace(&mut self) {
        let store = &self.chat.store;
        let stays = store.requested_thread().is_some_and(|id| match shown_thread(store, id) {
            ShownThread::Original => true,
            ShownThread::Bound(binding) => binding.shares_original() && store.selected() == Some(id),
            _ => false,
        });
        if !stays {
            self.chat.store.clear_selection();
        }
    }

    /// Have the chat make the user's new threads in the workspace the plugin of its project,
    /// the one at `ix`, proposes: read again each time the chat shows. A new thread asked
    /// for meanwhile waits for it.
    pub(super) fn propose_new_threads(&mut self, ide: &Model<Ide>, ix: usize, of: ChatOf, messages: Sender<Message>) {
        self.chat.store.set_creation(CreationState::Loading);
        let proposing = bindings::person_thread(ide, ix);
        self.proposal = Some(runtime::spawn(async move {
            let proposed = match proposing {
                Ok(proposing) => proposing.await,
                Err(error) => Err(error),
            };
            let creation = match proposed {
                Ok(Proposal::Made(made)) => CreationState::Ready { binding: made.binding, pinned: made.pinned },
                Ok(Proposal::Asks(_)) => CreationState::Asks,
                Err(error) => CreationState::Refused(format!("{error:#}")),
            };
            let _ = messages.send(Message::Then(Box::new(move |app| app.chats().set_creation(&of, creation)))).await;
        }));
    }
}

/// Where the thread `id` of the chat of `store` works; a closed one has no workspace of its
/// own loaded, and shows with the project's original.
pub fn shown_thread(store: &Store, id: &ThreadId) -> ShownThread {
    match store.selection_loading(id) {
        true => ShownThread::Loading,
        false if store.is_closed(id) => ShownThread::Original,
        false => ShownThread::of(store.listed_threads().find(|thread| thread.id == *id)),
    }
}
