//! Keep the selected workspace, active threads and live subagents in sync with the host.
use std::collections::HashSet;

use agent_chat_model::closing::{Closed, close_together};
use gpui_kit::Context;
use loft_protocol::{Event, EventEnvelope, ForkKind, Thread, ThreadId, ThreadStatus};

use super::{AppStore, StoreEvent, named_by, outbox_changed};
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
        self.renames.keep(&mut self.workspace.threads);
        self.sync_request_subs();
        if self.outbox().told(named_by(&event.event)) {
            outbox_changed(cx);
        }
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
                } else {
                    // A message can be written in it before the host tells of it here.
                    self.send_waiting(cx);
                }
            }
            Event::ThreadDeleted { thread_id } => {
                if self.outbox().forget(thread_id) {
                    outbox_changed(cx);
                }
                self.forget_thread(thread_id, cx);
            }
            _ => {}
        }
        cx.notify();
    }

    fn on_thread_updated(&mut self, thread: &Thread, changes: ThreadChanges, cx: &mut Context<Self>) {
        let reopened = changes.activity && thread.active_at_ms != Some(0);
        if reopened {
            self.closes.told_open(&thread.id);
        }
        let was_active = self.is_active(&thread.id);
        let shown_closed = self.take_closes(thread, changes.activity);
        if thread.active_at_ms != Some(0) {
            self.follow_status(thread, changes.previous);
        }
        if changes.activity || (thread.active_at_ms.is_none() && changes.previous != Some(thread.status)) {
            self.follow_host_threads(cx);
        }
        // Only now does the list of active threads lack all that closed.
        match shown_closed {
            Some(Closed::ShowsNext) => self.follow_close(true, cx),
            Some(Closed::Plain) => self.follow_close(false, cx),
            Some(Closed::Reopened) | None => {}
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

    /// When `thread` is closed, which it `just` became or was, take those that closed with
    /// it as closed too; how to follow that, when the thread shown is one of them.
    fn take_closes(&mut self, thread: &Thread, just: bool) -> Option<Closed> {
        if thread.active_at_ms != Some(0) {
            return None;
        }
        let told = self.closes.told(&thread.id);
        if !just {
            return None;
        }
        let mut shown_closed = (self.selected.as_ref() == Some(&thread.id)).then_some(told);
        for id in close_together(&mut self.workspace.threads, thread) {
            let told = self.closes.told(&id);
            if self.selected.as_ref() == Some(&id) {
                shown_closed = Some(told);
            }
        }
        shown_closed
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
        for thread in self.workspace.threads.iter().filter(|thread| thread.active_at_ms != Some(0)) {
            self.closes.told_open(&thread.id);
        }
        if self.outbox().told(self.workspace.threads.iter().flat_map(|thread| &thread.dropped_messages)) {
            outbox_changed(cx);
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
        let Some(client) = self.client.clone() else {
            return;
        };
        let watched: HashSet<_> = self.subs.values().cloned().collect();
        let unwatched: Vec<_> = self.threads.keys().filter(|id| !watched.contains(*id)).cloned().collect();
        for id in unwatched {
            self.follow_thread(&client, id);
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
                }) && (is_working(t.status) || t.goes_on())
            })
            .map(|t| t.id.clone())
            .collect()
    }
}
