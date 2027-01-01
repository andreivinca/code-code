//! Which agents are at work: a client of agent-chat's host on each machine reached, which
//! hears how every thread there stands, whatever its folder.

use std::collections::HashMap;

use agent_chat_model::active::{ActiveDot, ActiveThreads as _};
use agent_chat_model::closing::ClosingThreads;
use agent_chat_model::outbox::Outbox;
use agent_chat_model::scope::ChatScope;
use agent_chat_tui::{News, Store, Where};
use code_code_chat::kept::KeptChat;
use code_code_chat::runtime;
use loft_protocol::ThreadId;
use tokio::sync::mpsc::UnboundedReceiver;

use super::Feed;

/// The hosts watched, one per machine (this one under `None`).
#[derive(Default)]
pub(super) struct Watch {
    hosts: HashMap<Option<String>, Host>,
}

struct Host {
    store: Store,
    feed: Feed,
}

/// A client of the host at `place`, which leaves out the threads `closing` and sends
/// what of `outbox` waits for it, and what it is to take.
pub(super) fn connect(place: Where, closing: ClosingThreads, outbox: Outbox) -> (Store, UnboundedReceiver<News>) {
    Store::watching(runtime::handle(), place, closing, outbox)
}

impl Watch {
    /// Stop watching the hosts of all but `machines`.
    pub(super) fn keep(&mut self, machines: &[Option<String>]) {
        self.hosts.retain(|machine, _| machines.contains(machine));
    }

    pub(super) fn has(&self, machine: &Option<String>) -> bool {
        self.hosts.contains_key(machine)
    }

    pub(super) fn add(&mut self, machine: Option<String>, store: Store, feed: Feed) {
        self.hosts.insert(machine, Host { store, feed });
    }

    /// What the host of `machine` says, while it is watched.
    pub(super) fn store_mut(&mut self, machine: &Option<String>) -> Option<&mut Store> {
        self.hosts.get_mut(machine).map(|host| &mut host.store)
    }

    pub(super) fn machines(&self) -> impl Iterator<Item = &Option<String>> {
        self.hosts.keys()
    }

    /// Have the messages that wait for a host watched go to it.
    pub(super) fn follow_outbox(&mut self) {
        for host in self.hosts.values_mut() {
            host.store.follow_outbox();
        }
    }

    pub(super) fn take(&mut self, feed: u64, news: News) {
        if let Some(host) = self.hosts.values_mut().find(|host| host.feed.id == feed) {
            host.store.take(news);
        }
    }

    /// The active threads of the chat `kept`, which lists those of `scope` and shows
    /// `shown`; none while its machine is not watched.
    pub(super) fn dots(&self, kept: &KeptChat, scope: &ChatScope, shown: Option<&ThreadId>) -> Vec<ActiveDot> {
        let Some(host) = self.hosts.get(kept.machine()) else {
            return Vec::new();
        };
        host.store.dots_of(scope, |folder| kept.is_in(folder), kept.list(), &kept.elsewhere(), shown)
    }

    /// The threads of the chat `kept` that were worked in, active or not, as [`Self::dots`]
    /// finds them.
    pub(super) fn history(&self, kept: &KeptChat, scope: &ChatScope) -> Vec<ActiveDot> {
        let host = self.hosts.get(kept.machine());
        host.map(|host| host.store.history_of(scope, |folder| kept.is_in(folder), &kept.elsewhere())).unwrap_or_default()
    }

    /// How many agents work now, on all the machines watched.
    pub(super) fn working(&self) -> usize {
        self.hosts.values().map(|host| host.store.working()).sum()
    }
}
