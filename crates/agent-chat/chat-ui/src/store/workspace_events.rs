//! Keep the selected workspace, active threads and live subagents in sync with the host.
use std::collections::HashSet;

use agent_chat_model::closing::Closed;
use gpui_kit::Context;
use loft_protocol::{Event, EventEnvelope, ForkKind, Thread, ThreadId, ThreadStatus, Topic};

use super::{AppStore, StoreEvent};
use crate::active::is_working;

/// Compare with the previous record before the client replaces and reorders it.
#[derive(Default)]
struct ThreadChanges {
    previous: Option<ThreadStatus>,
    activity: bool,
    destination: bool,
    session_started: bool,
    commands: bool,
}

impl ThreadChanges {
    fn between(old: Option<&Thread>, thread: &Thread) -> Self {
        Self {
            previous: old.map(|t| t.status),
            activity: old.and_then(|t| t.active_at_ms) != thread.active_at_ms,
            destination: old.is_none_or(|t| t.workspace_revision != thread.workspace_revision || t.workspace != thread.workspace),
            session_started: thread.native_session_id.is_some() && old.is_none_or(|t| t.native_session_id.is_none()),
            commands: old.is_some_and(|t| {
                t.command_info != thread.command_info || t.slash_commands != thread.slash_commands || t.harness != thread.harness
            }),
        }
    }
}

impl AppStore {
    pub(super) fn on_workspace_event(&mut self, event: &EventEnvelope, cx: &mut Context<Self>) {
        let changes = match &event.event {
            Event::ThreadUpdated { thread } | Event::ThreadCreated { thread } => {
                let old = self.workspace.threads.iter().find(|t| t.id == thread.id);
                ThreadChanges::between(old, thread)
            }
            _ => ThreadChanges::default(),
        };
        if !self.workspace.apply_event(event) {
            return;
        }
        self.sync_request_subs();
        match &event.event {
            Event::ThreadUpdated { thread } | Event::ThreadCreated { thread } => {
                if changes.destination && self.requested_thread() == Some(&thread.id) {
                    self.refresh_selection(cx);
                }
                if let Some(parent) = thread.parent.as_ref().filter(|parent| parent.kind == ForkKind::Spawned)
                    && let Some(entity) = self.threads.get(&parent.thread_id)
                {
                    let live = self.live_spawned(&parent.thread_id);
                    entity.update(cx, |t, cx| t.set_live_spawned(live, cx));
                }
                if matches!(event.event, Event::ThreadUpdated { .. }) {
                    self.on_thread_updated(thread, changes, cx);
                }
            }
            Event::ThreadDeleted { thread_id } => self.forget_thread(thread_id, cx),
            _ => {}
        }
        cx.notify();
    }

    fn on_thread_updated(&mut self, thread: &Thread, changes: ThreadChanges, cx: &mut Context<Self>) {
        let was_active = self.is_active(&thread.id);
        let closed = (thread.active_at_ms == Some(0)).then(|| self.closes.told(&thread.id));
        if changes.activity && self.selected.as_ref() == Some(&thread.id) {
            match closed {
                Some(Closed::ShowsNext) => self.follow_close(true, cx),
                Some(Closed::Plain) => self.follow_close(false, cx),
                Some(Closed::Reopened) | None => {}
            }
        }
        if thread.active_at_ms != Some(0) {
            self.follow_status(thread, changes.previous);
        }
        if changes.activity || (thread.active_at_ms.is_none() && changes.previous != Some(thread.status)) {
            self.follow_host_threads(cx);
        }
        // Another client opened it again, or its agent works: its workspace can show.
        if !was_active && self.is_active(&thread.id) && self.requested_thread() == Some(&thread.id) {
            self.refresh_selection(cx);
        }
        // A first session may have told the daemon which
        // models this agent offers (ACP).
        let turn_ended = changes.previous == Some(ThreadStatus::Running) && thread.status != ThreadStatus::Running;
        if (changes.session_started || turn_ended) && self.models.get(&thread.harness).is_none_or(Vec::is_empty) {
            self.fetch_models(thread.harness.clone(), cx);
        }
        if changes.commands {
            cx.emit(StoreEvent::CommandsUpdated);
        }
    }

    /// The daemon's thread list is in: let go of threads it no longer has
    /// (one deleted since this window last showed it, say), then watch the
    /// open ones.
    pub(super) fn on_workspace_snapshot(&mut self, cx: &mut Context<Self>) {
        let listed: HashSet<_> = self.workspace.threads.iter().map(|thread| &thread.id).collect();
        let gone: HashSet<_> = self.threads.keys().chain(self.selected.iter())
            .filter(|id| !listed.contains(*id))
            .cloned()
            .collect();
        for id in gone {
            self.forget_thread(&id, cx);
        }
        self.ws_ready = true;
        self.resume_creation(cx);
        // One closed already when it was shown stays, to be read.
        let was_active = self.selected.as_ref().is_some_and(|id| self.is_active(id));
        self.follow_host_threads(cx);
        if let Some(id) = self.selected.as_ref().filter(|_| was_active)
            && self.workspace.threads.iter().any(|t| &t.id == id && t.active_at_ms == Some(0))
        {
            self.follow_close(false, cx);
        }
        self.keep_selection_listed(cx);
        let Some(client) = &self.client else {
            return;
        };
        let watched: HashSet<_> = self.subs.values().cloned().collect();
        for id in self.threads.keys() {
            if !watched.contains(id) {
                let sub = client.subscribe(Topic::Thread(id.clone()));
                self.subs.insert(sub, id.clone());
            }
        }
    }

    /// Threads `parent`'s agent started that are still running.
    pub(super) fn live_spawned(&self, parent: &ThreadId) -> HashSet<ThreadId> {
        self.workspace
            .threads
            .iter()
            .filter(|t| {
                t.parent.as_ref().is_some_and(|p| {
                    &p.thread_id == parent && p.kind == ForkKind::Spawned
                }) && (is_working(t.status) || t.is_waiting())
            })
            .map(|t| t.id.clone())
            .collect()
    }
}
