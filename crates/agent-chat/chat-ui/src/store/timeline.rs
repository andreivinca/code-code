// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf: crates/loft-ui/src/store.rs, and changed for the embedded chat. Per-thread state and rows separated from the host connection; a thread started with code-code's `send_chat_message` shows as one started with `spawn_thread`. How the rows are told to the list (`plan_row_sync`) is 20186eb8's.
//! One conversation's model, timeline rows, scroll position and rendered documents.

use agent_chat_model::background::LeftRunning;
use agent_chat_model::outbox::{Outbox, Standing, Unsent, named_by};
use agent_chat_model::turns;

use super::{AppStore, is_noise, request_in, spawned_thread_id, starts_thread};
use gpui_kit::component::message_scroller::MessageScrollerState;
use gpui_kit::component::text::TextViewState;
use gpui_kit::{AppContext as _, Context, Entity, WeakEntity};
use loft_client::model::ThreadModel;
use loft_protocol::{
    Delta, ErrorBody, Event, ItemBody, ItemId, ItemStatus, MessageId, Request, Response, Snapshot, ThreadId,
};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use crate::attachments::PendingImage;
use crate::outbox::{files_of, outbox_changed};

/// Something the user said (as opposed to the agent's work).
fn is_said(item: &loft_protocol::Item) -> bool {
    matches!(item.body, ItemBody::UserMessage { .. })
}

/// What of a turn's `work` stays in view while it is folded under "Worked
/// for …": what the user said along the way (a steer is part of the
/// conversation, not of the agent's work), agents still at work, and views
/// the agent drew (they are part of its answer, not a step towards it).
fn shown_when_folded(
    items: &[loft_protocol::Item],
    work: &[usize],
    still_running: impl Fn(usize) -> bool,
) -> Vec<usize> {
    work.iter()
        .copied()
        .filter(|&i| is_said(&items[i]) || crate::view::is_view(&items[i]) || still_running(i))
        .collect()
}

/// Whether item `ix` is something the user said into a turn already under
/// way (a steer), not the message that started it.
pub fn is_steer(items: &[loft_protocol::Item], ix: usize) -> bool {
    let Some(item) = items.get(ix).filter(|item| is_said(item)) else {
        return false;
    };
    let Some(turn) = &item.turn_id else {
        return false;
    };
    items[..ix]
        .iter()
        .rev()
        .take_while(|earlier| earlier.turn_id.as_ref() == Some(turn))
        .any(|earlier| earlier.parent_id.is_none() && !is_said(earlier))
}

/// Compact counts for a turn's work header ("12 steps · 28 reads · 14 cmds").
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkStats {
    pub steps: usize,
    pub reads: usize,
    pub edits: usize,
    pub commands: usize,
    pub searches: usize,
    pub fetches: usize,
    pub mcp: usize,
    pub agents: usize,
    pub other: usize,
}

impl WorkStats {
    /// Compact label for the right side of a turn's work header.
    pub fn label(&self) -> Option<String> {
        if self.steps == 0 {
            return None;
        }
        let mut parts = Vec::new();
        parts.push(format!(
            "{} {}",
            self.steps,
            if self.steps == 1 { "step" } else { "steps" }
        ));
        let kinds = [
            (self.edits, "edit", "edits"),
            (self.reads, "read", "reads"),
            (self.commands, "cmd", "cmds"),
            (self.searches, "search", "searches"),
            (self.agents, "agent", "agents"),
            (self.fetches, "page", "pages"),
            (self.mcp, "MCP", "MCP"),
            (self.other, "tool", "tools"),
        ];
        for (n, one, many) in kinds.into_iter().filter(|(n, _, _)| *n > 0).take(3) {
            parts.push(format!("{n} {}", if n == 1 { one } else { many }));
        }
        Some(parts.join(" · "))
    }
}

/// A display row in the timeline. Consecutive tool calls fold into one
/// group row; each finished turn gets a footer row.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Item(usize),
    /// A run of top-level tool calls (item indices).
    ToolGroup {
        members: Vec<usize>,
    },
    /// A turn's work (thinking, tools, interim notes) under one header:
    /// "Working for 12s" while it runs, "Worked for 1m 58s ›" after.
    Work {
        turn_ix: usize,
        open: bool,
        stats: WorkStats,
    },
    /// Older completed steps folded into one expandable bar during a running turn.
    WorkRollup {
        key: ItemId,
        steps: usize,
        tools: Vec<usize>,
        expanded: bool,
    },
    /// One step of a turn's work on the timeline rail: an optional thought
    /// paired with the tool calls it immediately led to.
    WorkStep {
        reasoning: Option<usize>,
        tools: Vec<usize>,
        active: bool,
        first: bool,
        last: bool,
    },
    /// The agent is between steps (or hasn't answered yet).
    Pending,
    /// No turn running, but background work the agent started is.
    LeftRunning,
    /// A report asked for with `/context` or `/usage` (index into `cards`).
    Card(usize),
    TurnFooter {
        turn_ix: usize,
    },
    /// The agent's usage limit stopped the thread: when it resets, and
    /// whether the thread carries on then.
    Limit,
    /// The worktree's work is all in its base (offer to clean it up), or
    /// it was cleaned up (the next message makes a new one).
    Worktree,
    /// A message of yours waiting for the turn to end (its id in the
    /// thread's queue), in the order they'll go.
    Queued(u64),
    /// A message of yours the host has not confirmed: the last rows, in the
    /// order written.
    Unsent { id: MessageId, standing: Standing },
}

impl Row {
    fn same_kind(&self, other: &Self) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }

    /// Whether `self` and `other` occupy the same logical row slot even if
    /// in-place metadata (e.g. a live turn's step counts, active/last flags,
    /// or appended tool group members) changed. Keeping matching slots out of
    /// `ListState::splice` preserves measured heights and the reader's scroll
    /// anchor while new responses arrive.
    fn same_slot(&self, other: &Self) -> bool {
        match (self, other) {
            (Row::Item(a), Row::Item(b)) => a == b,
            (Row::ToolGroup { members: a }, Row::ToolGroup { members: b }) => {
                !a.is_empty() && a.first() == b.first()
            }
            (
                Row::Work {
                    turn_ix: a,
                    open: oa,
                    ..
                },
                Row::Work {
                    turn_ix: b,
                    open: ob,
                    ..
                },
            ) => a == b && oa == ob,
            (Row::WorkRollup { key: a, .. }, Row::WorkRollup { key: b, .. }) => a == b,
            (
                Row::WorkStep {
                    reasoning: ra,
                    tools: ta,
                    ..
                },
                Row::WorkStep {
                    reasoning: rb,
                    tools: tb,
                    ..
                },
            ) => {
                (ra.is_some() && ra == rb)
                    || (ra.is_none() && rb.is_none() && !ta.is_empty() && ta.first() == tb.first())
            }
            (Row::Pending, Row::Pending)
            | (Row::LeftRunning, Row::LeftRunning)
            | (Row::Limit, Row::Limit)
            | (Row::Worktree, Row::Worktree) => true,
            (Row::Card(a), Row::Card(b)) => a == b,
            (Row::TurnFooter { turn_ix: a }, Row::TurnFooter { turn_ix: b }) => a == b,
            (Row::Queued(a), Row::Queued(b)) => a == b,
            (Row::Unsent { id: a, .. }, Row::Unsent { id: b, .. }) => a == b,
            _ => false,
        }
    }
}

/// Stable identity for the row at the top of the viewport, used to keep a
/// scrolled-up reader in place across snapshot resyncs and row rebuilds.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ScrollBookmark {
    Item(ItemId),
    TurnWork(loft_protocol::TurnId),
    TurnFooter(loft_protocol::TurnId),
    Row(usize),
}

/// Minimal virtual-list update between two timeline row slices.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RowSyncPlan {
    /// Ranges of old rows to replace, and how many new rows go in place of
    /// each, last range first (so earlier ones keep their indexes).
    splices: Vec<(std::ops::Range<usize>, usize)>,
    /// Indices in `new_rows` whose slot stayed in place but whose content
    /// changed (must be remeasured without losing their size hint or scroll
    /// anchor).
    remeasure: Vec<usize>,
    /// Row to scroll to when the row a scrolled-up reader was on is gone
    /// (folded away, say). One that is still there is spliced around instead,
    /// which keeps how far into it they had read.
    restore_row: Option<usize>,
}

/// Replace `old` rows with `new` ones, leaving the row `keep` (its old and new
/// index) in the list. A splice over the row at the top of the viewport would
/// send the reader to that row's start.
fn splices_around(
    old: std::ops::Range<usize>,
    new: std::ops::Range<usize>,
    keep: Option<(usize, usize)>,
) -> Vec<(std::ops::Range<usize>, usize)> {
    let mut splices = match keep {
        Some((was, now)) => vec![
            (was + 1..old.end, new.end - (now + 1)),
            (old.start..was, now - new.start),
        ],
        None => vec![(old, new.len())],
    };
    splices.retain(|(range, count)| !range.is_empty() || *count > 0);
    splices
}

fn plan_row_sync(
    old: &[Row],
    new: &[Row],
    was_following: bool,
    top_ix: usize,
    changed_row: Option<usize>,
    bookmark_row: impl FnOnce() -> Option<usize>,
) -> RowSyncPlan {
    let old_len = old.len();
    let new_len = new.len();
    let prefix = old
        .iter()
        .zip(new)
        .take_while(|(a, b)| a.same_slot(b))
        .count();
    let rem_old = old_len - prefix;
    let rem_new = new_len - prefix;
    let suffix = (0..rem_old.min(rem_new))
        .take_while(|&j| old[old_len - 1 - j].same_slot(&new[new_len - 1 - j]))
        .count();
    let old_mid_end = old_len - suffix;
    let new_mid = prefix..new_len - suffix;

    let mut remeasure = Vec::new();
    for i in 0..prefix {
        if old[i] != new[i] {
            remeasure.push(i);
        }
    }
    for j in 0..suffix {
        if old[old_len - 1 - j] != new[new_len - 1 - j] {
            remeasure.push(new_len - 1 - j);
        }
    }
    if let Some(row) = changed_row
        && !new_mid.contains(&row)
        && !remeasure.contains(&row)
    {
        remeasure.push(row);
    }

    let mut keep = None;
    let mut restore_row = None;
    if !was_following && (prefix..old_mid_end).contains(&top_ix) {
        let row = &old[top_ix];
        // The bookmark first: it names the item, and indexes may have moved.
        let now = bookmark_row().or_else(|| {
            new[new_mid.clone()]
                .iter()
                .position(|r| row.same_slot(r))
                .map(|off| prefix + off)
        });
        match now {
            Some(now) if new_mid.contains(&now) && row.same_kind(&new[now]) => {
                keep = Some((top_ix, now));
                if !remeasure.contains(&now) {
                    remeasure.push(now);
                }
            }
            Some(now) => restore_row = Some(now),
            None => restore_row = (new_len > 0 && prefix >= new_len).then(|| new_len - 1),
        }
    }

    RowSyncPlan {
        splices: splices_around(prefix..old_mid_end, new_mid, keep),
        remeasure,
        restore_row,
    }
}

/// How long a running turn must sit with nothing in progress before the
/// timeline says "Thinking…".
const PENDING_AFTER: Duration = Duration::from_millis(700);

/// One open thread: its mirrored model plus view-side state (display rows,
/// scroll list, markdown documents, expansion state).
pub struct ThreadState {
    pub id: ThreadId,
    /// The host explicitly reported this turn was gone, even if a reconnect
    /// sends the same stale snapshot again.
    absent_turn: Option<loft_protocol::TurnId>,
    pub model: Option<ThreadModel>,
    pub rows: Vec<Row>,
    pub scroller: Entity<MessageScrollerState>,
    pub markdown: HashMap<ItemId, Entity<TextViewState>>,
    /// Tool groups / reasoning items the user expanded or collapsed,
    /// keyed by their first item id. `true` = expanded.
    pub expanded: HashMap<ItemId, bool>,
    /// Reports asked for in this window (`/context`, `/usage`); not saved.
    pub cards: Vec<InfoCard>,
    /// Repaints while a turn runs (its elapsed time).
    ticker: Option<gpui_kit::Task<()>>,
    /// When an item last changed: "Thinking…" waits for a quiet moment so
    /// it doesn't blink between back-to-back tool calls.
    last_activity: Option<web_time::Instant>,
    /// A message to scroll to once the thread has loaded (a search hit).
    reveal: Option<ItemId>,
    /// Threads this one's agent started that are still running: their
    /// cards stay in view even under a folded "Worked for …".
    live_spawned: std::collections::HashSet<ThreadId>,
    /// Where your messages' rows were drawn this frame (row → bounds), and
    /// which of them were in view at the last paint (the turn map's lit
    /// ticks).
    pub drawn_messages:
        std::rc::Rc<std::cell::RefCell<HashMap<usize, gpui_kit::Bounds<gpui_kit::Pixels>>>>,
    pub visible_messages: std::rc::Rc<std::cell::RefCell<Vec<usize>>>,
    /// Turns from before turns kept their changes, asked for once (the
    /// daemon then keeps them on the turn).
    asked_changes: HashSet<loft_protocol::TurnId>,
    /// Turns whose "changed files" card is open (they start folded).
    pub open_diffs: HashSet<loft_protocol::TurnId>,
    store: WeakEntity<AppStore>,
    outbox: Outbox,
    /// Your messages the host has not confirmed, with what is attached to them.
    unsent: Vec<(Unsent, Rc<[PendingImage]>)>,
    /// The conversation came on the connection there is: the host tells what changes in it.
    is_current: bool,
    /// Earlier turns have been asked for and haven't come yet.
    loading_older: bool,
    /// Subagents whose whole run has been asked for (since the snapshot).
    steps_asked: HashSet<ItemId>,
    /// The daemon is on another computer (a browser, an SSH host): paths in
    /// replies are asked about rather than looked at.
    elsewhere: bool,
}

/// How close to the top of a thread's loaded turns the reader gets before
/// the turns before them are asked for, in rows.
const OLDER_WITHIN_ROWS: usize = 8;

impl ThreadState {
    pub(super) fn no_running_turn(&mut self, stopping: loft_protocol::TurnId, cx: &mut Context<Self>) -> bool {
        let Some(model) = self.model.as_mut() else { return false };
        if model.running_turn().is_none_or(|turn| turn.id != stopping) {
            return false;
        }
        self.absent_turn = Some(stopping);
        turns::reconcile(model, false, self.absent_turn.as_ref());
        self.sync_rows(None, cx);
        cx.notify();
        true
    }

    pub(super) fn new(id: ThreadId, store: WeakEntity<AppStore>, outbox: Outbox, elsewhere: bool, cx: &mut Context<Self>) -> Self {
        let scroller = cx.new(|cx| MessageScrollerState::new(0, cx));
        // Near the top of what is here: the turns before come in.
        cx.observe(&scroller, |this: &mut Self, scroller, cx| {
            if this.has_older()
                && !this.loading_older
                && scroller.read(cx).logical_scroll_top().item_ix < OLDER_WITHIN_ROWS
            {
                this.load_older(cx);
            }
        })
        .detach();
        // A picture from another computer is drawn at its size once it has
        // come, so rows measured before then are measured again.
        cx.observe_global::<crate::host::PictureArrived>(|this: &mut Self, cx| {
            if this.elsewhere {
                this.scroller.update(cx, |s, cx| s.remeasure(cx));
            }
        })
        .detach();
        Self {
            absent_turn: None,
            asked_changes: HashSet::new(),
            open_diffs: HashSet::new(),
            store,
            unsent: outbox.of(&id).into_iter().map(|message| (message.clone(), files_of(&message))).collect(),
            outbox,
            is_current: false,
            model: None,
            rows: Vec::new(),
            scroller,
            markdown: HashMap::new(),
            expanded: HashMap::new(),
            cards: Vec::new(),
            ticker: None,
            last_activity: None,
            reveal: None,
            live_spawned: Default::default(),
            drawn_messages: Default::default(),
            visible_messages: Default::default(),
            loading_older: false,
            steps_asked: HashSet::new(),
            elsewhere,
            id,
        }
    }

    /// The connection ended: what the host does with the thread from now on is not told.
    pub(super) fn is_cut_off(&mut self) {
        self.is_current = false;
    }

    /// The message `id` the host has not confirmed, with what is attached to it.
    pub(crate) fn unsent(&self, id: &MessageId) -> Option<(&Unsent, &[PendingImage])> {
        self.unsent.iter().find(|(message, _)| message.id == *id).map(|(message, files)| (message, &**files))
    }

    /// Whether you wrote something here the host has not confirmed.
    pub(crate) fn has_unsent(&self) -> bool {
        !self.unsent.is_empty()
    }

    /// The outbox changed: show what it holds for this thread. One just written comes into view.
    pub(crate) fn follow_outbox(&mut self, cx: &mut Context<Self>) {
        if self.is_current && self.outbox.conversation_is_current(&self.id) {
            outbox_changed(cx);
        }
        let last = self.unsent.last().map(|(message, _)| message.id.clone());
        if !self.take_unsent() {
            return;
        }
        self.sync_rows(None, cx);
        if self.unsent.last().is_some_and(|(message, _)| last.is_none_or(|last| message.id > last)) {
            self.scroller.update(cx, |s, cx| s.scroll_to_end(cx));
        }
        cx.notify();
    }

    /// Take what the outbox holds for this thread now; whether it is different.
    fn take_unsent(&mut self) -> bool {
        let now = self.outbox.of(&self.id);
        if now.len() == self.unsent.len() && now.iter().zip(&self.unsent).all(|(message, (shown, _))| message.stands_as(shown)) {
            return false;
        }
        let mut before = std::mem::take(&mut self.unsent);
        self.unsent = now
            .into_iter()
            .map(|message| {
                let files = before.iter_mut().find(|(had, _)| had.id == message.id).map(|(_, files)| files.clone());
                let files = files.unwrap_or_else(|| files_of(&message));
                (message, files)
            })
            .collect();
        true
    }

    /// Whether earlier turns are still to come (a long thread comes in
    /// part, its last turns first).
    pub fn has_older(&self) -> bool {
        self.model.as_ref().is_some_and(|m| m.older)
    }

    /// Ask for the turns before those here (once at a time).
    pub fn load_older(&mut self, cx: &mut Context<Self>) {
        let Some(ordinal) = self
            .model
            .as_ref()
            .filter(|m| m.older)
            .and_then(|m| m.first_ordinal())
        else {
            return;
        };
        if std::mem::replace(&mut self.loading_older, true) {
            return;
        }
        let body = Request::ThreadItems {
            thread_id: self.id.clone(),
            page: loft_protocol::ItemsPage::Before { ordinal },
        };
        self.fetch(body, cx, |this, result, cx| {
            this.loading_older = false;
            match result {
                Ok(Response::Items { items, older }) => this.take_older(items, older, cx),
                Ok(_) => {}
                Err(err) => tracing::warn!(err = %err.message, "earlier turns"),
            }
        });
    }

    /// Ask for everything subagent `of` did (its row only has its latest
    /// steps), once.
    pub fn load_steps(&mut self, of: &ItemId, cx: &mut Context<Self>) {
        if self.model.is_none() || !self.steps_asked.insert(of.clone()) {
            return;
        }
        let body = Request::ThreadItems {
            thread_id: self.id.clone(),
            page: loft_protocol::ItemsPage::Steps { of: of.clone() },
        };
        let of = of.clone();
        self.fetch(body, cx, move |this, result, cx| match result {
            Ok(Response::Items { items, .. }) => this.take_steps(items, cx),
            Ok(_) => {}
            Err(err) => {
                // Asked again the next time its tab is drawn.
                this.steps_asked.remove(&of);
                tracing::warn!(err = %err.message, "a subagent's steps");
            }
        });
    }

    /// Send `body` once the update this runs in is over (it may be the
    /// store's own, which can't be read until then).
    fn fetch(
        &mut self,
        body: Request,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<Response, ErrorBody>, &mut Context<Self>) + 'static,
    ) {
        let (this, store) = (cx.entity().downgrade(), self.store.clone());
        cx.defer(move |cx| {
            let Some(store) = store.upgrade() else {
                return;
            };
            let _ = this.update(cx, |_, cx| request_in(&store, body, cx, then));
        });
    }

    /// Earlier turns came: they go in above, where the reader is stays put.
    fn take_older(&mut self, items: Vec<loft_protocol::Item>, older: bool, cx: &mut Context<Self>) {
        if self.model.is_none() {
            return;
        }
        self.merge_keeping_cards(items.clone());
        if let Some(model) = self.model.as_mut() {
            model.older = older;
        }
        for item in &items {
            self.sync_markdown(&item.id, &item.body, cx);
        }
        self.drawn_messages.borrow_mut().clear();
        self.visible_messages.borrow_mut().clear();
        let before = self.rows.len();
        self.rebuild_rows();
        let added = self.rows.len().saturating_sub(before);
        tracing::debug!(
            items = items.len(),
            rows = added,
            older,
            "earlier turns came"
        );
        self.scroller.update(cx, |s, cx| {
            s.prepend(added, cx);
        });
        // A message asked to be shown may be in what came.
        if let Some(id) = self.reveal.take() {
            match self.row_of_item(&id) {
                Some(row) => self.scroller.update(cx, |s, cx| {
                    tracing::debug!(row, "showing the message asked for");
                    s.scroll_to_item(row, cx);
                }),
                None => {
                    self.reveal = Some(id);
                    self.load_older(cx);
                }
            }
        }
        cx.notify();
    }

    /// A subagent's whole run came (for its tab).
    fn take_steps(&mut self, items: Vec<loft_protocol::Item>, cx: &mut Context<Self>) {
        if self.model.is_none() {
            return;
        }
        let bookmark = self.reader_at(cx);
        self.merge_keeping_cards(items.clone());
        for item in &items {
            self.sync_markdown(&item.id, &item.body, cx);
        }
        tracing::debug!(items = items.len(), "a subagent's steps came");
        // Steps aren't timeline rows; their indexes moved, though.
        self.sync_rows_from(None, &bookmark, cx);
        cx.notify();
    }

    /// Which of the threads this one started are running (from the store).
    pub fn set_live_spawned(
        &mut self,
        live: std::collections::HashSet<ThreadId>,
        cx: &mut Context<Self>,
    ) {
        if live == self.live_spawned {
            return;
        }
        self.live_spawned = live;
        if self.model.is_none() {
            return;
        }
        self.sync_rows(None, cx);
        let Some(model) = self.model.as_ref() else {
            return;
        };
        // Agent rows change size as their agents finish (a group folds).
        let agent_rows: Vec<usize> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                matches!(r, Row::ToolGroup { members }
                    if members.iter().any(|&i| is_agent(&model.items[i])))
            })
            .map(|(ix, _)| ix)
            .collect();
        self.scroller.update(cx, |s, cx| {
            for row in agent_rows {
                s.remeasure_items(row..row + 1, cx);
            }
        });
        cx.notify();
    }

    /// Scroll to a message: now if it's loaded, else once it is.
    pub fn reveal(&mut self, id: ItemId, cx: &mut Context<Self>) {
        match self.row_of_item(&id) {
            Some(row) => self.scroller.update(cx, |s, cx| {
                s.scroll_to_item(row, cx);
            }),
            None if self.model.is_none() => self.reveal = Some(id),
            // In an earlier turn not here yet: bring turns in until it is.
            None if self.has_older() => {
                self.reveal = Some(id);
                self.load_older(cx);
            }
            None => {}
        }
    }

    /// Scroll to the tool call `id`, opened, with what it is folded in.
    pub fn show_call(&mut self, id: ItemId, cx: &mut Context<Self>) {
        let turn = self.model.as_ref().and_then(|model| model.items.iter().find(|item| item.id == id)?.turn_id.clone());
        if let Some(turn) = turn && self.row_of_item(&id).is_none() {
            self.toggle_work(&turn, cx);
        }
        if let Some(Row::WorkRollup { key, expanded: false, .. }) = self.row_of_item(&id).map(|row| &self.rows[row]) {
            self.toggle_rollup(key.clone(), cx);
        }
        let group = match self.row_of_item(&id).map(|row| &self.rows[row]) {
            Some(Row::ToolGroup { members: calls } | Row::WorkStep { tools: calls, .. }) if calls.len() > 1 => self.item_id(calls[0]).map(crate::items::group_key),
            _ => None,
        };
        for folded in group.into_iter().chain([id.clone()]) {
            if !self.is_expanded(&folded, false) {
                self.toggle(folded, false, cx);
            }
        }
        self.reveal(id, cx);
    }

    fn item_id(&self, ix: usize) -> Option<&ItemId> {
        Some(&self.model.as_ref()?.items.get(ix)?.id)
    }

    pub fn toggle(&mut self, key: ItemId, default_open: bool, cx: &mut Context<Self>) {
        let open = self.expanded.get(&key).copied().unwrap_or(default_open);
        self.expanded.insert(key.clone(), !open);
        if let Some(row) = self.row_of_item(&key) {
            self.scroller.update(cx, |s, cx| {
                s.remeasure_items(row..row + 1, cx);
            });
        }
        cx.notify();
    }

    pub fn is_expanded(&self, key: &ItemId, default_open: bool) -> bool {
        self.expanded.get(key).copied().unwrap_or(default_open)
    }

    fn row_of_item(&self, id: &ItemId) -> Option<usize> {
        let model = self.model.as_ref()?;
        // Group and fold keys are an item's id, prefixed.
        let id =
            id.0.strip_prefix("group:")
                .or_else(|| id.0.strip_prefix("fold:"))
                .unwrap_or(&id.0);
        let mut ix = model.items.iter().position(|i| i.id.0 == id)?;
        // A subagent's step shows on its subagent's row.
        while let Some(parent) = &model.items[ix].parent_id {
            match model.items.iter().position(|i| &i.id == parent) {
                Some(p) => ix = p,
                None => break,
            }
        }
        self.rows.iter().position(|r| match r {
            Row::Item(i) => *i == ix,
            Row::ToolGroup { members } => members.contains(&ix),
            Row::WorkStep {
                reasoning, tools, ..
            } => *reasoning == Some(ix) || tools.contains(&ix),
            Row::WorkRollup { tools, .. } => tools.contains(&ix),
            Row::Work { .. }
            | Row::Pending
            | Row::LeftRunning
            | Row::TurnFooter { .. }
            | Row::Card(_)
            | Row::Limit
            | Row::Worktree
            | Row::Queued(_)
            | Row::Unsent { .. } => false,
        })
    }

    fn rebuild_rows(&mut self) -> Vec<Row> {
        let Some(model) = self.model.as_ref() else {
            return std::mem::take(&mut self.rows);
        };
        let mut rows = Vec::with_capacity(model.items.len());
        let items = &model.items;
        // Subagent activity lives in its own panel tab, not the main timeline.
        let top: Vec<usize> = (0..items.len())
            .filter(|&i| items[i].parent_id.is_none() && !is_noise(&items[i]))
            .collect();
        let mut k = 0;
        while k < top.len() {
            let turn_id = items[top[k]].turn_id.clone();
            let mut end = k + 1;
            while end < top.len() && turn_id.is_some() && items[top[end]].turn_id == turn_id {
                end += 1;
            }
            let run = &top[k..end];
            k = end;
            let turn_ix = turn_id
                .as_ref()
                .and_then(|id| model.turns.iter().position(|t| &t.id == id));
            let Some(turn_ix) = turn_ix else {
                push_runs(&mut rows, items, run);
                continue;
            };
            let turn = &model.turns[turn_ix];
            let done = turn.status.is_terminal();
            // Any cross-harness handoff divider + the prompt, then the work,
            // then (once done) the answer.
            let lead = run
                .iter()
                .take_while(|&&i| {
                    matches!(
                        items[i].body,
                        ItemBody::UserMessage { .. } | ItemBody::Handoff { .. }
                    )
                })
                .count();
            push_runs(&mut rows, items, &run[..lead]);
            let rest = &run[lead..];
            // A turn that ends on a notice and no reply (a compaction: what
            // it saved) has that for its answer.
            let closing_notice = rest
                .last()
                .is_some_and(|&i| matches!(items[i].body, ItemBody::Notice { .. }))
                .then(|| rest.len() - 1);
            let answer_at = done
                .then(|| {
                    rest.iter()
                        .rposition(|&i| matches!(items[i].body, ItemBody::AssistantMessage { .. }))
                        .or(closing_notice)
                })
                .flatten()
                .unwrap_or(rest.len());
            let is_error = |i: usize| matches!(items[i].body, ItemBody::Error { .. });
            let work: Vec<usize> = rest[..answer_at]
                .iter()
                .copied()
                .filter(|&i| !(done && is_error(i)))
                .collect();
            // A finished turn that only drew views has nothing to unfold.
            let only_views = done && work.iter().all(|&i| crate::view::is_view(&items[i]));
            let mut turn_open = true;
            let mut will_pend = false;
            if !done {
                // Between steps: say so, instead of looking stuck.
                // An agent working in the background isn't a step the
                // thread's own agent is on.
                let busy = work.iter().any(|&i| {
                    items[i].status == ItemStatus::InProgress
                        && !agent_chat_model::items::in_background(&items[i])
                }) || model.open_requests().next().is_some();
                // Only once things have gone quiet: the gap between one tool
                // call ending and the next starting would flash it.
                let settled = work.is_empty()
                    || self
                        .last_activity
                        .is_none_or(|t| t.elapsed() >= PENDING_AFTER);
                will_pend = !busy && settled;
            }
            if only_views {
                push_runs(&mut rows, items, &work);
            } else if !done || !work.is_empty() {
                let key = if done {
                    ItemId(format!("work:{}", turn.id.0))
                } else {
                    ItemId(format!("work-live:{}", turn.id.0))
                };
                let open = self.expanded.get(&key).copied().unwrap_or(!done);
                turn_open = open;
                let units = build_work_units(items, &work);
                let stats = work_stats(items, &work, &units);
                rows.push(Row::Work {
                    turn_ix,
                    open,
                    stats,
                });
                if open {
                    push_work_rows(
                        &mut rows,
                        items,
                        &turn.id,
                        units,
                        !done,
                        will_pend,
                        &self.expanded,
                        |i| has_open_approval(model, &items[i]),
                    );
                } else {
                    let shown = shown_when_folded(items, &work, |i| {
                        (is_agent(&items[i]) && agent_running(&items[i], &self.live_spawned))
                            || has_open_approval(model, &items[i])
                    });
                    push_runs(&mut rows, items, &shown);
                }
            }
            if !done {
                if turn_open && will_pend {
                    rows.push(Row::Pending);
                }
                continue;
            }
            let visible: Vec<usize> = rest[..answer_at]
                .iter()
                .copied()
                .filter(|&i| is_error(i))
                .chain(rest[answer_at..].iter().copied())
                .collect();
            push_runs(&mut rows, items, &visible);
            rows.push(Row::TurnFooter { turn_ix });
        }
        if LeftRunning::of(&model.thread).is_some() {
            rows.push(Row::LeftRunning);
        }
        // Reports sit where they were asked: before the first row holding a
        // later item.
        for (ix, card) in self.cards.iter().enumerate() {
            let at = rows
                .iter()
                .position(|r| match r {
                    Row::Item(i) => *i >= card.after,
                    Row::ToolGroup { members } => members.first().is_some_and(|i| *i >= card.after),
                    Row::WorkStep {
                        reasoning, tools, ..
                    } => reasoning
                        .iter()
                        .chain(tools.iter())
                        .copied()
                        .min()
                        .is_some_and(|i| i >= card.after),
                    Row::WorkRollup { tools, .. } => {
                        tools.first().is_some_and(|i| *i >= card.after)
                    }
                    _ => false,
                })
                .unwrap_or(rows.len());
            rows.insert(at, Row::Card(ix));
        }
        if model.thread.limit.is_some() && model.running_turn().is_none() {
            rows.push(Row::Limit);
        }
        let released = matches!(
            model.thread.workspace,
            loft_protocol::ThreadWorkspace::Released { .. }
        );
        if (model.thread.landed || released)
            && model.running_turn().is_none()
            && model.thread.status != loft_protocol::ThreadStatus::Archived
            && !model.items.is_empty()
        {
            rows.push(Row::Worktree);
        }
        rows.extend(model.queue.iter().map(|m| Row::Queued(m.id)));
        rows.extend(self.unsent.iter().map(|(message, _)| Row::Unsent { id: message.id.clone(), standing: message.standing() }));
        std::mem::replace(&mut self.rows, rows)
    }

    /// Merge fetched items in. Reports sit before a given item (by index),
    /// so they are pinned to that item's place again after.
    fn merge_keeping_cards(&mut self, mut items: Vec<loft_protocol::Item>) {
        let pins = self.card_pins();
        let Some(model) = self.model.as_mut() else {
            return;
        };
        turns::reconcile_page(model, &mut items);
        model.merge(items);
        self.repin_cards(pins);
    }

    /// The ordinal of the item each report sits before (none: at the end).
    fn card_pins(&self) -> Vec<Option<u64>> {
        let Some(model) = self.model.as_ref() else {
            return vec![None; self.cards.len()];
        };
        self.cards
            .iter()
            .map(|card| model.items.get(card.after).map(|i| i.ordinal))
            .collect()
    }

    /// Put each report back before the item it was pinned to by
    /// [`Self::card_pins`], wherever that item now is.
    fn repin_cards(&mut self, pins: Vec<Option<u64>>) {
        let Some(model) = self.model.as_ref() else {
            return;
        };
        for (card, pin) in self.cards.iter_mut().zip(pins) {
            card.after = match pin {
                Some(ordinal) => model.items.partition_point(|i| i.ordinal < ordinal),
                None => model.items.len(),
            };
        }
    }

    /// Ask the agent for a report and show it as a card here.
    pub fn add_card(
        &mut self,
        kind: loft_protocol::AgentInfoKind,
        client: Option<loft_client::Client>,
        cx: &mut Context<Self>,
    ) {
        let after = self.model.as_ref().map_or(0, |m| m.items.len());
        self.cards.push(InfoCard {
            kind,
            after,
            state: CardState::Loading,
            open: true,
            week: false,
            filter: 0,
            model: 0,
            expanded: Vec::new(),
        });
        let ix = self.cards.len() - 1;
        self.sync_rows(None, cx);
        self.load_card(ix, client, cx);
        self.scroller.update(cx, |s, cx| s.scroll_to_end(cx));
    }

    /// (Re)load card `ix` from the agent.
    pub fn load_card(
        &mut self,
        ix: usize,
        client: Option<loft_client::Client>,
        cx: &mut Context<Self>,
    ) {
        let Some(card) = self.cards.get_mut(ix) else {
            return;
        };
        let Some(client) = client else {
            card.state = CardState::Failed("not connected to agentloftd".into());
            cx.notify();
            return;
        };
        card.state = CardState::Loading;
        let body = Request::AgentInfo {
            thread_id: self.id.clone(),
            kind: card.kind,
        };
        cx.spawn(async move |this, cx| {
            let state = match client.request(body).await {
                Ok(Response::AgentInfo { info }) => CardState::Ready(info),
                Ok(_) => CardState::Failed("unexpected answer".into()),
                Err(err) => CardState::Failed(err.message),
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(card) = this.cards.get_mut(ix) {
                    card.state = state;
                }
                if let Some(row) = this.rows.iter().position(|r| *r == Row::Card(ix)) {
                    this.scroller.update(cx, |s, cx| {
                        s.remeasure_items(row..row + 1, cx);
                    });
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn remove_card(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix < self.cards.len() {
            self.cards.remove(ix);
            self.sync_rows(None, cx);
            cx.notify();
        }
    }

    /// Change how card `ix` is shown (its controls), then redraw it.
    pub fn card_ui(&mut self, ix: usize, f: impl FnOnce(&mut InfoCard), cx: &mut Context<Self>) {
        if let Some(card) = self.cards.get_mut(ix) {
            f(card);
            if let Some(row) = self.rows.iter().position(|r| *r == Row::Card(ix)) {
                self.scroller.update(cx, |s, cx| {
                    s.remeasure_items(row..row + 1, cx);
                });
            }
            cx.notify();
        }
    }

    /// Fold or unfold a card's details.
    pub fn toggle_card(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(card) = self.cards.get_mut(ix) {
            card.open = !card.open;
            if let Some(row) = self.rows.iter().position(|r| *r == Row::Card(ix)) {
                self.scroller.update(cx, |s, cx| {
                    s.remeasure_items(row..row + 1, cx);
                });
            }
            cx.notify();
        }
    }

    /// Fold or unfold a turn's work (finished or currently running).
    pub fn toggle_work(&mut self, turn: &loft_protocol::TurnId, cx: &mut Context<Self>) {
        let done = self
            .model
            .as_ref()
            .and_then(|m| m.turns.iter().find(|t| &t.id == turn))
            .is_none_or(|t| t.status.is_terminal());
        let key = if done {
            ItemId(format!("work:{}", turn.0))
        } else {
            ItemId(format!("work-live:{}", turn.0))
        };
        let open = self.expanded.get(&key).copied().unwrap_or(!done);
        self.expanded.insert(key, !open);
        self.sync_rows(None, cx);
        cx.notify();
    }

    /// Expand or collapse a rolling-window rollup of earlier steps.
    pub fn toggle_rollup(&mut self, key: ItemId, cx: &mut Context<Self>) {
        let open = self.expanded.get(&key).copied().unwrap_or(false);
        self.expanded.insert(key, !open);
        self.sync_rows(None, cx);
        cx.notify();
    }

    /// While a turn runs, repaint every second so "Working for 12s" ticks
    /// (and "Thinking…" shows once a pause has lasted).
    fn ensure_ticker(&mut self, cx: &mut Context<Self>) {
        let running = self
            .model
            .as_ref()
            .is_some_and(|m| m.running_turn().is_some());
        if !running || self.ticker.is_some() {
            return;
        }
        self.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = this.update(cx, |t, cx| {
                    let running = t.model.as_ref().is_some_and(|m| m.running_turn().is_some());
                    t.sync_rows(None, cx);
                    cx.notify();
                    if !running {
                        t.ticker = None;
                    }
                    running
                });
                if !matches!(alive, Ok(true)) {
                    break;
                }
            }
        }));
    }

    /// Turns that ended before turns kept their changes: ask the daemon
    /// once, and it keeps them on the turn (the card shows on its update).
    fn fetch_turn_diffs(&mut self, cx: &mut Context<Self>) {
        let Some(model) = self.model.as_ref() else {
            return;
        };
        let wanted: Vec<_> = model
            .turns
            .iter()
            .filter(|t| t.status.is_terminal() && t.changes.is_none())
            .filter(|t| t.checkpoint_before.is_some() && t.checkpoint_after.is_some())
            .filter(|t| !self.asked_changes.contains(&t.id))
            .map(|t| t.id.clone())
            .collect();
        if wanted.is_empty() {
            return;
        }
        self.asked_changes.extend(wanted.iter().cloned());
        // This runs inside the store's own updates (snapshots, events), so
        // the requests go out once that update is over.
        let (this, store) = (cx.entity().downgrade(), self.store.clone());
        cx.defer(move |cx| {
            let Some(store) = store.upgrade() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                for turn_id in wanted {
                    let body = Request::GetDiff {
                        thread_id: this.id.clone(),
                        scope: loft_protocol::DiffScope::Turn(turn_id),
                        from: None,
                    };
                    request_in(&store, body, cx, |_, _, _| {});
                }
            });
        });
    }

    /// The card under a turn changed height.
    fn remeasure_turn_footer(&mut self, turn_id: &loft_protocol::TurnId, cx: &mut Context<Self>) {
        let Some(model) = self.model.as_ref() else {
            return;
        };
        let Some(turn_ix) = model.turns.iter().position(|t| &t.id == turn_id) else {
            return;
        };
        if let Some(row) = self
            .rows
            .iter()
            .position(|r| matches!(r, Row::TurnFooter { turn_ix: ix } if *ix == turn_ix))
        {
            self.scroller
                .update(cx, |s, cx| s.remeasure_items(row..row + 1, cx));
        }
        cx.notify();
    }

    pub fn toggle_turn_diff(&mut self, turn_id: &loft_protocol::TurnId, cx: &mut Context<Self>) {
        if !self.open_diffs.remove(turn_id) {
            self.open_diffs.insert(turn_id.clone());
        }
        self.remeasure_turn_footer(turn_id, cx);
    }

    /// Capture a stable bookmark for the row at `row_ix` so scroll position
    /// can be restored after a snapshot resync or row rebuild.
    fn scroll_bookmark(&self, row_ix: usize) -> ScrollBookmark {
        let Some(model) = self.model.as_ref() else {
            return ScrollBookmark::Row(row_ix);
        };
        let item_id = |ix: usize| {
            model
                .items
                .get(ix)
                .map(|i| ScrollBookmark::Item(i.id.clone()))
        };
        match self.rows.get(row_ix) {
            Some(Row::Item(i)) => item_id(*i).unwrap_or(ScrollBookmark::Row(row_ix)),
            Some(Row::ToolGroup { members }) => members
                .first()
                .and_then(|i| item_id(*i))
                .unwrap_or(ScrollBookmark::Row(row_ix)),
            Some(Row::WorkStep {
                reasoning, tools, ..
            }) => reasoning
                .or_else(|| tools.first().copied())
                .and_then(item_id)
                .unwrap_or(ScrollBookmark::Row(row_ix)),
            Some(Row::WorkRollup { tools, .. }) => tools
                .first()
                .and_then(|i| item_id(*i))
                .unwrap_or(ScrollBookmark::Row(row_ix)),
            Some(Row::Work { turn_ix, .. }) => model
                .turns
                .get(*turn_ix)
                .map(|t| ScrollBookmark::TurnWork(t.id.clone()))
                .unwrap_or(ScrollBookmark::Row(row_ix)),
            Some(Row::TurnFooter { turn_ix }) => model
                .turns
                .get(*turn_ix)
                .map(|t| ScrollBookmark::TurnFooter(t.id.clone()))
                .unwrap_or(ScrollBookmark::Row(row_ix)),
            _ => ScrollBookmark::Row(row_ix),
        }
    }

    fn row_of_bookmark(&self, bookmark: &ScrollBookmark) -> Option<usize> {
        let model = self.model.as_ref()?;
        match bookmark {
            ScrollBookmark::Item(id) => self.row_of_item(id),
            ScrollBookmark::TurnWork(turn_id) => {
                let turn_ix = model.turns.iter().position(|t| &t.id == turn_id)?;
                self.rows
                    .iter()
                    .position(|r| matches!(r, Row::Work { turn_ix: ix, .. } if *ix == turn_ix))
            }
            ScrollBookmark::TurnFooter(turn_id) => {
                let turn_ix = model.turns.iter().position(|t| &t.id == turn_id)?;
                self.rows
                    .iter()
                    .position(|r| matches!(r, Row::TurnFooter { turn_ix: ix } if *ix == turn_ix))
            }
            ScrollBookmark::Row(ix) => {
                (!self.rows.is_empty()).then(|| (*ix).min(self.rows.len() - 1))
            }
        }
    }

    /// The row at the top of the viewport, to keep the reader in it when the rows
    /// change. Taken before the thread's items do: that moves the indexes rows hold.
    fn reader_at(&self, cx: &Context<Self>) -> ScrollBookmark {
        self.scroll_bookmark(self.scroller.read(cx).logical_scroll_top().item_ix)
    }

    /// Rebuild rows and tell the virtual list what changed.
    fn sync_rows(&mut self, changed_item: Option<&ItemId>, cx: &mut Context<Self>) {
        let bookmark = self.reader_at(cx);
        self.sync_rows_from(changed_item, &bookmark, cx);
    }

    /// `sync_rows`, for a reader whose top row was `bookmark`.
    fn sync_rows_from(
        &mut self,
        changed_item: Option<&ItemId>,
        bookmark: &ScrollBookmark,
        cx: &mut Context<Self>,
    ) {
        let old = self.rebuild_rows();
        self.ensure_ticker(cx);
        self.fetch_turn_diffs(cx);
        let changed_row = changed_item.and_then(|id| self.row_of_item(id));
        self.splice_rows(&old, changed_row, bookmark, cx);
    }

    /// Tell the virtual list which rows differ from `old`, the rows before
    /// the last rebuild, so the rows that stay keep their heights and the
    /// reader, whose top row was `bookmark`, stays where they are.
    fn splice_rows(
        &mut self,
        old: &[Row],
        changed_row: Option<usize>,
        bookmark: &ScrollBookmark,
        cx: &mut Context<Self>,
    ) {
        let (was_following, top_ix) = {
            let scroller = self.scroller.read(cx);
            (scroller.is_following_tail(), scroller.logical_scroll_top().item_ix)
        };
        let plan = plan_row_sync(old, &self.rows, was_following, top_ix, changed_row, || {
            // A bare index says nothing about where the row went.
            (!matches!(bookmark, ScrollBookmark::Row(_)))
                .then(|| self.row_of_bookmark(bookmark))
                .flatten()
        });
        self.scroller.update(cx, |s, cx| {
            for (range, count) in plan.splices {
                s.splice(range, count, cx);
            }
            for row in plan.remeasure {
                s.remeasure_items(row..row + 1, cx);
            }
            if let Some(row) = plan.restore_row {
                s.scroll_to_item(row, cx);
            }
        });
    }

    pub(super) fn apply_snapshot(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        let Some(model) = ThreadModel::from_snapshot(snapshot) else {
            return;
        };
        self.markdown.clear();
        // What was fetched besides went with the old model.
        self.steps_asked.clear();
        self.loading_older = false;
        // Markdown documents are built lazily when rows
        // scroll into view (`ensure_markdown_for_row`) so opening long threads
        // never blocks the UI thread parsing hundreds of off-screen replies.
        let pins = self.card_pins();
        let bookmark = self.reader_at(cx);
        let shown = self.model.replace(model);
        let resent = shown.is_some();
        if let Some(shown) = shown {
            self.keep_earlier_turns(shown);
            self.repin_cards(pins);
        }
        if let Some(model) = self.model.as_mut() {
            turns::reconcile(model, true, self.absent_turn.as_ref());
        }
        self.is_current = true;
        if self.model.as_ref().is_some_and(|model| self.outbox.conversation_came(model)) {
            self.take_unsent();
            outbox_changed(cx);
        }
        let old = self.rebuild_rows();
        self.ensure_ticker(cx);
        self.fetch_turn_diffs(cx);
        let wanted = self.reveal.take();
        let reveal = wanted.as_ref().and_then(|id| self.row_of_item(id));
        if let Some(id) = wanted.filter(|_| reveal.is_none() && self.has_older()) {
            // In an earlier turn: bring turns in until it is here.
            self.reveal = Some(id);
            self.load_older(cx);
        }
        // Sent again (the connection came back, or the host fell behind):
        // the reader stays where they were.
        if resent {
            self.splice_rows(&old, None, &bookmark, cx);
        }
        let count = self.rows.len();
        self.scroller.update(cx, |s, cx| {
            if resent {
                // What a row shows may have grown meanwhile.
                s.remeasure_items(0..count, cx);
            } else {
                s.reset(count, cx);
            }
            match reveal {
                Some(row) => {
                    s.scroll_to_item(row, cx);
                }
                None if !resent => s.scroll_to_end(cx),
                None => {}
            }
        });
        cx.notify();
    }

    /// Keep the turns brought in before the thread's snapshot came again:
    /// it carries only the latest ones, and the earlier ones don't change.
    fn keep_earlier_turns(&mut self, shown: ThreadModel) {
        let Some(model) = self.model.as_mut() else {
            return;
        };
        let Some(first) = model.first_ordinal() else {
            return;
        };
        if shown
            .first_ordinal()
            .is_none_or(|shown_first| shown_first >= first)
        {
            return;
        }
        let earlier: Vec<loft_protocol::Item> = shown
            .items
            .into_iter()
            .filter(|item| item.ordinal < first)
            .collect();
        model.merge(earlier);
        model.older = shown.older;
    }

    pub(super) fn apply_event(&mut self, env: &loft_protocol::EventEnvelope, cx: &mut Context<Self>) {
        let Some(model) = self.model.as_mut() else {
            return;
        };
        let queued = model.queue.len();
        if !model.apply_event(env) {
            return;
        }
        match &env.event {
            Event::TurnStarted { .. } | Event::TurnUpdated { .. } => turns::reconcile(model, false, self.absent_turn.as_ref()),
            Event::ThreadUpdated { .. } => turns::reconcile(model, true, self.absent_turn.as_ref()),
            _ => {}
        }
        // Shown here until now, it shows as the host has it from now on.
        let from_here = self.outbox.told(named_by(&env.event));
        // A message joined the queue: bring it into view.
        let joined = model.queue.len() > queued && !from_here;
        if from_here {
            self.take_unsent();
            outbox_changed(cx);
        }
        let changed = match &env.event {
            Event::ItemUpserted { item } => {
                self.last_activity = Some(web_time::Instant::now());
                if self.markdown.contains_key(&item.id) || item.status == ItemStatus::InProgress {
                    self.sync_markdown(&item.id, &item.body, cx);
                }
                Some(item.id.clone())
            }
            Event::RequestOpened { request } | Event::RequestUpdated { request } => {
                request.item_id.clone()
            }
            _ => None,
        };
        self.sync_rows(changed.as_ref(), cx);
        if joined {
            self.scroller.update(cx, |s, cx| s.scroll_to_end(cx));
        }
        // A turn's changes came in: its card appears under it.
        if let Event::TurnUpdated { turn } = &env.event {
            self.remeasure_turn_footer(&turn.id, cx);
        }
        cx.notify();
    }

    pub(super) fn apply_delta(&mut self, delta: &Delta, cx: &mut Context<Self>) {
        let Some(model) = self.model.as_mut() else {
            return;
        };
        if !model.apply_delta(delta) {
            return;
        }
        let Some(item) = model.items.iter().find(|i| i.id == delta.item_id) else {
            return;
        };
        // Borrowed where it lies: a copy of the body for every chunk is the
        // whole of a reply (or of a command's output, megabytes of it) over
        // and over as it grows.
        if let ItemBody::AssistantMessage { text } = &item.body {
            // `set_text` appends incrementally when the new text extends the old.
            Self::sync_markdown_text(&mut self.markdown, &item.id, text, cx);
            // A chunk that may close an inline code span, on a daemon
            // elsewhere: what is in it might be a file there.
            if self.elsewhere && delta.text.contains('`') {
                let (id, text) = (item.id.clone(), text.clone());
                self.ask_which_are_files(&id, &text, cx);
            }
        }
        if let Some(row) = self.row_of_item(&delta.item_id) {
            self.scroller.update(cx, |s, cx| {
                s.remeasure_items(row..row + 1, cx);
            });
        }
        cx.notify();
    }

    /// An item's row changed height by itself (a view's page grew):
    /// measure it again.
    pub(crate) fn remeasure(&mut self, id: &ItemId, cx: &mut Context<Self>) {
        if let Some(row) = self.row_of_item(id) {
            self.scroller.update(cx, |s, cx| {
                s.remeasure_items(row..row + 1, cx);
            });
        }
    }

    /// Cheap read-only check before calling [`Self::ensure_markdown_for_row`].
    pub(crate) fn needs_markdown_for_row(&self, row_ix: usize) -> bool {
        let (Some(model), Some(Row::Item(i))) = (self.model.as_ref(), self.rows.get(row_ix)) else {
            return false;
        };
        let Some(item) = model.items.get(*i) else {
            return false;
        };
        matches!(item.body, ItemBody::AssistantMessage { .. })
            && !self.markdown.contains_key(&item.id)
    }

    /// Lazily parse and cache the Markdown `TextViewState` for a visible row.
    pub(crate) fn ensure_markdown_for_row(&mut self, row_ix: usize, cx: &mut Context<Self>) {
        let Some(&Row::Item(i)) = self.rows.get(row_ix) else {
            return;
        };
        let Some((id, text)) = self
            .model
            .as_ref()
            .and_then(|m| m.items.get(i))
            .and_then(|item| match &item.body {
                ItemBody::AssistantMessage { text } if !self.markdown.contains_key(&item.id) => {
                    Some((item.id.clone(), text.clone()))
                }
                _ => None,
            })
        else {
            return;
        };
        Self::sync_markdown_text(&mut self.markdown, &id, &text, cx);
        if text.contains('`') {
            self.ask_which_are_files(&id, &text, cx);
        }
    }

    /// The Markdown document of item `ix`, a reply or a message of yours,
    /// made now if it has none yet (find in the conversation highlights
    /// in it, so it needs one even off screen).
    pub(crate) fn ensure_markdown_for_item(
        &mut self,
        ix: usize,
        cx: &mut Context<Self>,
    ) -> Option<Entity<TextViewState>> {
        let item = self.model.as_ref()?.items.get(ix)?;
        if let Some(md) = self.markdown.get(&item.id) {
            return Some(md.clone());
        }
        let (id, text, reply) = match &item.body {
            ItemBody::AssistantMessage { text } => (item.id.clone(), text.clone(), true),
            ItemBody::UserMessage { text, .. } => {
                let (text, _) = crate::thread_ref::split(text);
                (item.id.clone(), crate::items::user_markdown(&text), false)
            }
            _ => return None,
        };
        Self::sync_markdown_text(&mut self.markdown, &id, &text, cx);
        if reply && text.contains('`') {
            self.ask_which_are_files(&id, &text, cx);
        }
        self.markdown.get(&id).cloned()
    }

    /// Lazily parse Markdown for visible assistant messages of a subagent tab.
    pub(crate) fn ensure_markdown_for_parent(&mut self, parent: &ItemId, cx: &mut Context<Self>) {
        let missing: Vec<(ItemId, String)> = self
            .model
            .as_ref()
            .into_iter()
            .flat_map(|m| &m.items)
            .filter(|i| i.parent_id.as_ref() == Some(parent))
            .filter_map(|item| match &item.body {
                ItemBody::AssistantMessage { text } if !self.markdown.contains_key(&item.id) => {
                    Some((item.id.clone(), text.clone()))
                }
                _ => None,
            })
            .collect();
        for (id, text) in missing {
            Self::sync_markdown_text(&mut self.markdown, &id, &text, cx);
            if text.contains('`') {
                self.ask_which_are_files(&id, &text, cx);
            }
        }
    }

    /// Keep a markdown document per assistant message in sync with its text.
    fn sync_markdown(&mut self, id: &ItemId, body: &ItemBody, cx: &mut Context<Self>) {
        if let ItemBody::AssistantMessage { text } = body {
            Self::sync_markdown_text(&mut self.markdown, id, text, cx);
            self.ask_which_are_files(id, text, cx);
        }
    }

    /// On another computer (a browser, a window on an SSH host): ask its
    /// daemon which paths in the reply are files, so they link to them as
    /// they do on the desktop (`file_links`). The reply is read again once
    /// one is.
    fn ask_which_are_files(&mut self, id: &ItemId, text: &str, cx: &mut Context<Self>) {
        // (Not the store's to say here: it may be mid-update, with this
        // thread inside it.)
        if !self.elsewhere {
            return;
        }
        let Some(cwd) = self.model.as_ref().map(|m| m.thread.cwd.clone()) else {
            return;
        };
        let paths = crate::file_links::paths_to_ask(&self.id, text, &cwd);
        if paths.is_empty() {
            return;
        }
        let body = Request::FilesExist {
            paths: paths
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect(),
            thread_id: Some(self.id.clone()),
        };
        let item = id.clone();
        self.fetch(body, cx, move |this, result, cx| {
            let files = match result {
                Ok(Response::FilesExist { files }) => Some(files),
                _ => None,
            };
            if crate::file_links::record(&this.id, &paths, files.as_deref()) {
                this.read_again(&item, cx);
            }
        });
    }

    /// Parse a reply's Markdown again (what its paths are has changed).
    fn read_again(&mut self, item: &ItemId, cx: &mut Context<Self>) {
        let Some(text) = self.model.as_ref().and_then(|m| {
            m.items
                .iter()
                .find(|i| &i.id == item)
                .and_then(|i| match &i.body {
                    ItemBody::AssistantMessage { text } => Some(text.clone()),
                    _ => None,
                })
        }) else {
            return;
        };
        if let Some(md) = self.markdown.get(item) {
            let text = crate::items::sized_images(&text).into_owned();
            md.update(cx, |md, cx| {
                // Set to something else first: the same text is no change.
                md.set_text("", cx);
                md.set_text(&text, cx);
            });
        }
        cx.notify();
    }

    /// [`Self::sync_markdown`] for a reply's text, with only the documents
    /// borrowed (the text may be the model's own).
    fn sync_markdown_text(
        markdown: &mut HashMap<ItemId, Entity<TextViewState>>,
        id: &ItemId,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        let text = &*crate::items::sized_images(text);
        match markdown.get(id) {
            Some(md) => md.update(cx, |md, cx| md.set_text(text, cx)),
            None => {
                let md = cx.new(|cx| TextViewState::markdown(text, cx).selectable(true));
                markdown.insert(id.clone(), md);
            }
        }
    }
}

/// A report from the agent shown in the timeline.
pub struct InfoCard {
    pub kind: loft_protocol::AgentInfoKind,
    /// Shown after the first `after` items.
    pub after: usize,
    pub state: CardState,
    /// Details unfolded.
    pub open: bool,
    /// Usage: the last week rather than the last day.
    pub week: bool,
    /// Usage: which kind of source to list (0 = all).
    pub filter: usize,
    /// Usage: the model the breakdown shows.
    pub model: usize,
    /// Context: sections unfolded (MCP tools, memory files, …).
    pub expanded: Vec<&'static str>,
}

pub enum CardState {
    Loading,
    Ready(serde_json::Value),
    Failed(String),
}

/// A subagent (Task/Agent call) or a thread the agent started
/// ([`starts_thread`]): shown as an agent card.
pub(crate) fn is_agent(item: &loft_protocol::Item) -> bool {
    matches!(&item.body, ItemBody::ToolCall { tool_kind, tool, title, input, .. }
        if *tool_kind == loft_protocol::ToolKind::Subagent
            || starts_thread(tool, title, input))
}

/// Whether an agent card's agent is still at work.
pub(crate) fn agent_running(
    item: &loft_protocol::Item,
    live_spawned: &std::collections::HashSet<ThreadId>,
) -> bool {
    match &item.body {
        // Not `subagent_status(..).running`: that also works out what the
        // card says (a walk through the thread's items and several copies
        // of the agent's report), and this is asked of every agent of every
        // folded turn each time the rows are rebuilt.
        ItemBody::ToolCall {
            tool_kind: loft_protocol::ToolKind::Subagent,
            ..
        } => crate::items::subagent_running(item),
        ItemBody::ToolCall { output, .. } => {
            item.status == ItemStatus::InProgress
                || output
                    .as_deref()
                    .and_then(spawned_thread_id)
                    .is_some_and(|id| live_spawned.contains(&id))
        }
        _ => false,
    }
}

/// Recent steps kept visible in the rolling window while a turn runs.
const ROLLING_WINDOW: usize = 3;
/// Minimum older completed steps before folding them into a rollup bar.
const MIN_ROLLUP_STEPS: usize = 2;

enum WorkUnit {
    Step {
        reasoning: Option<usize>,
        tools: Vec<usize>,
    },
    Other(Row),
}

fn is_step_tool(item: &loft_protocol::Item) -> bool {
    matches!(item.body, ItemBody::ToolCall { .. })
        && !is_agent(item)
        && !crate::ask::is_record(item)
        && !crate::view::is_view(item)
        && crate::artifacts::published(item).is_none()
}

fn has_open_approval(model: &ThreadModel, item: &loft_protocol::Item) -> bool {
    model
        .request_for_item(&item.id)
        .is_some_and(|r| r.status == loft_protocol::RequestStatus::Open && !crate::ask::is_form(r))
}

/// Pair each thought with the tool calls it immediately triggers; leave steers,
/// interim notes, subagents, artifacts, views and questions as standalone rows.
fn build_work_units(items: &[loft_protocol::Item], work: &[usize]) -> Vec<WorkUnit> {
    let mut units = Vec::new();
    let mut k = 0;
    while k < work.len() {
        let ix = work[k];
        if matches!(items[ix].body, ItemBody::Reasoning { .. }) {
            k += 1;
            let mut tools = Vec::new();
            while k < work.len() && is_step_tool(&items[work[k]]) {
                tools.push(work[k]);
                k += 1;
            }
            units.push(WorkUnit::Step {
                reasoning: Some(ix),
                tools,
            });
        } else if is_step_tool(&items[ix]) {
            let mut tools = Vec::new();
            while k < work.len() && is_step_tool(&items[work[k]]) {
                tools.push(work[k]);
                k += 1;
            }
            units.push(WorkUnit::Step {
                reasoning: None,
                tools,
            });
        } else if is_agent(&items[ix]) {
            let mut members = Vec::new();
            while k < work.len() && is_agent(&items[work[k]]) {
                members.push(work[k]);
                k += 1;
            }
            units.push(WorkUnit::Other(Row::ToolGroup { members }));
        } else if crate::artifacts::published(&items[ix]).is_some() {
            units.push(WorkUnit::Other(Row::ToolGroup { members: vec![ix] }));
            k += 1;
        } else {
            units.push(WorkUnit::Other(Row::Item(ix)));
            k += 1;
        }
    }
    units
}

fn work_stats(items: &[loft_protocol::Item], work: &[usize], units: &[WorkUnit]) -> WorkStats {
    use loft_protocol::ToolKind;
    let mut stats = WorkStats::default();
    for unit in units {
        match unit {
            WorkUnit::Step { .. } => stats.steps += 1,
            WorkUnit::Other(Row::Item(i))
                if !is_said(&items[*i]) && !crate::view::is_view(&items[*i]) =>
            {
                stats.steps += 1;
            }
            WorkUnit::Other(Row::ToolGroup { .. }) => stats.steps += 1,
            WorkUnit::Other(_) => {}
        }
    }
    for &i in work {
        if crate::ask::is_record(&items[i]) || crate::view::is_view(&items[i]) {
            continue;
        }
        if let ItemBody::ToolCall { tool_kind, .. } = &items[i].body {
            match tool_kind {
                ToolKind::FileRead => stats.reads += 1,
                ToolKind::FileChange => stats.edits += 1,
                ToolKind::Command => stats.commands += 1,
                ToolKind::Search => stats.searches += 1,
                ToolKind::WebFetch => stats.fetches += 1,
                ToolKind::Mcp => stats.mcp += 1,
                ToolKind::Subagent => stats.agents += 1,
                ToolKind::Todo | ToolKind::Other => stats.other += 1,
            }
        }
    }
    stats
}

/// Emit rows for a turn's `work`: paired `WorkStep`s on a timeline rail, with
/// older completed steps folded into a `WorkRollup` while the turn is running.
#[allow(clippy::too_many_arguments)]
fn push_work_rows(
    rows: &mut Vec<Row>,
    items: &[loft_protocol::Item],
    turn_id: &loft_protocol::TurnId,
    units: Vec<WorkUnit>,
    running: bool,
    pending: bool,
    expanded: &HashMap<ItemId, bool>,
    open_approval: impl Fn(usize) -> bool,
) {
    let step_in_progress = |reasoning: Option<usize>, tools: &[usize]| -> bool {
        reasoning.is_some_and(|i| items[i].status == ItemStatus::InProgress)
            || tools
                .iter()
                .any(|&i| items[i].status == ItemStatus::InProgress)
    };
    let step_has_approval = |tools: &[usize]| -> bool { tools.iter().any(|&i| open_approval(i)) };

    let any_in_progress = units.iter().any(|u| match u {
        WorkUnit::Step { reasoning, tools } => step_in_progress(*reasoning, tools),
        WorkUnit::Other(_) => false,
    });
    let last_step_ix = units
        .iter()
        .rposition(|u| matches!(u, WorkUnit::Step { .. }));

    let total_steps = units
        .iter()
        .filter(|u| matches!(u, WorkUnit::Step { .. }))
        .count();
    let keep_from = if running && total_steps >= ROLLING_WINDOW + MIN_ROLLUP_STEPS {
        let mut seen = 0usize;
        let target = total_steps - ROLLING_WINDOW;
        units
            .iter()
            .position(|u| {
                if matches!(u, WorkUnit::Step { .. }) {
                    if seen == target {
                        return true;
                    }
                    seen += 1;
                }
                false
            })
            .unwrap_or(0)
    } else {
        0
    };

    let make_step = |unit_ix: usize, reasoning: Option<usize>, tools: Vec<usize>| -> Row {
        let active = running
            && (step_in_progress(reasoning, &tools)
                || (!any_in_progress && !pending && last_step_ix == Some(unit_ix)));
        Row::WorkStep {
            reasoning,
            tools,
            active,
            first: false,
            last: false,
        }
    };

    let mut work_rows: Vec<Row> = Vec::with_capacity(units.len());
    let mut folded_run: Vec<(usize, Option<usize>, Vec<usize>)> = Vec::new();

    let flush_run = |run: &mut Vec<(usize, Option<usize>, Vec<usize>)>, out: &mut Vec<Row>| {
        if run.is_empty() {
            return;
        }
        if run.len() >= MIN_ROLLUP_STEPS {
            let first_item = run[0]
                .1
                .or_else(|| run[0].2.first().copied())
                .map(|i| items[i].id.0.as_str())
                .unwrap_or("0");
            let key = ItemId(format!("rollup:{}:{first_item}", turn_id.0));
            let is_open = expanded.get(&key).copied().unwrap_or(false);
            let rollup_tools: Vec<usize> = run
                .iter()
                .flat_map(|(_, _, tools)| tools.iter().copied())
                .collect();
            out.push(Row::WorkRollup {
                key,
                steps: run.len(),
                tools: rollup_tools,
                expanded: is_open,
            });
            if is_open {
                for (ix, reasoning, tools) in run.drain(..) {
                    out.push(make_step(ix, reasoning, tools));
                }
            } else {
                run.clear();
            }
        } else {
            for (ix, reasoning, tools) in run.drain(..) {
                out.push(make_step(ix, reasoning, tools));
            }
        }
    };

    for (unit_ix, unit) in units.into_iter().enumerate() {
        match unit {
            WorkUnit::Step { reasoning, tools }
                if unit_ix < keep_from
                    && !step_in_progress(reasoning, &tools)
                    && !step_has_approval(&tools) =>
            {
                folded_run.push((unit_ix, reasoning, tools));
            }
            WorkUnit::Step { reasoning, tools } => {
                flush_run(&mut folded_run, &mut work_rows);
                work_rows.push(make_step(unit_ix, reasoning, tools));
            }
            WorkUnit::Other(row) => {
                flush_run(&mut folded_run, &mut work_rows);
                work_rows.push(row);
            }
        }
    }
    flush_run(&mut folded_run, &mut work_rows);

    for i in 0..work_rows.len() {
        let prev_step = i > 0 && matches!(work_rows[i - 1], Row::WorkStep { .. });
        let next_step = i + 1 < work_rows.len() && matches!(work_rows[i + 1], Row::WorkStep { .. });
        if let Row::WorkStep { first, last, .. } = &mut work_rows[i] {
            *first = !prev_step;
            *last = !next_step;
        }
    }
    rows.extend(work_rows);
}

/// Rows for a list of top-level items: consecutive tool calls fold into
/// one group row; consecutive agents share an agents card.
pub(crate) fn push_runs(rows: &mut Vec<Row>, items: &[loft_protocol::Item], ixs: &[usize]) {
    let is_subagent = |i: usize| is_agent(&items[i]);
    // Questions, plans and views stand on their own, not in a tool group.
    let is_tool = |i: usize| is_step_tool(&items[i]);
    let mut k = 0;
    while k < ixs.len() {
        if is_tool(ixs[k]) {
            let mut members = Vec::new();
            while k < ixs.len() && is_tool(ixs[k]) {
                members.push(ixs[k]);
                k += 1;
            }
            rows.push(Row::ToolGroup { members });
        } else if is_subagent(ixs[k]) {
            let mut members = Vec::new();
            while k < ixs.len() && is_subagent(ixs[k]) {
                members.push(ixs[k]);
                k += 1;
            }
            rows.push(Row::ToolGroup { members });
        } else {
            rows.push(Row::Item(ixs[k]));
            k += 1;
        }
    }
}

#[cfg(test)]
mod steer_tests {
    use super::*;
    use loft_protocol::{Item, ItemStatus, TurnId};

    fn item(turn: &TurnId, body: ItemBody) -> Item {
        Item {
            id: ItemId::new(),
            thread_id: ThreadId::new(),
            turn_id: Some(turn.clone()),
            ordinal: 0,
            status: ItemStatus::Completed,
            body,
            updated_at_ms: 0,
            parent_id: None,
            started_at_ms: None,
        }
    }

    fn said(turn: &TurnId, text: &str) -> Item {
        item(
            turn,
            ItemBody::UserMessage {
                text: text.into(),
                attachments: Vec::new(),
                message_id: None,
            },
        )
    }

    fn note(turn: &TurnId, text: &str) -> Item {
        item(turn, ItemBody::AssistantMessage { text: text.into() })
    }

    #[test]
    fn a_steer_stays_in_view_when_the_work_is_folded() {
        let (first, second) = (TurnId::new(), TurnId::new());
        let items = vec![
            said(&first, "do some work"),
            note(&first, "looking"),
            said(&first, "stop"),
            note(&first, "one more thing"),
            note(&first, "Stopped."),
            said(&second, "thanks"),
        ];
        // The prompt opens its turn; what is said into it later steers it.
        assert!(!is_steer(&items, 0));
        assert!(is_steer(&items, 2));
        assert!(!is_steer(&items, 1), "not something the user said");
        assert!(!is_steer(&items, 5), "the next turn's own prompt");
        assert!(!is_steer(&items, 99));

        // Folded, the steer shows and the agent's steps don't.
        let work = [1, 2, 3];
        assert_eq!(shown_when_folded(&items, &work, |_| false), [2]);
        // An agent still running stays too, in order.
        assert_eq!(shown_when_folded(&items, &work, |i| i == 3), [2, 3]);
        assert!(shown_when_folded(&items, &[1, 3], |_| false).is_empty());
    }

    #[test]
    fn two_messages_sent_together_are_both_the_prompt() {
        let turn = TurnId::new();
        let items = vec![
            said(&turn, "first"),
            said(&turn, "and this"),
            note(&turn, "ok"),
        ];
        assert!(!is_steer(&items, 0) && !is_steer(&items, 1));
    }

    fn thought(turn: &TurnId, text: &str, status: ItemStatus) -> Item {
        let mut it = item(turn, ItemBody::Reasoning { text: text.into() });
        it.status = status;
        it
    }

    fn tool(turn: &TurnId, kind: loft_protocol::ToolKind, status: ItemStatus) -> Item {
        let mut it = item(
            turn,
            ItemBody::ToolCall {
                tool: "Shell".into(),
                tool_kind: kind,
                title: "Shell".into(),
                input: serde_json::Value::Null,
                output: None,
                is_error: false,
                images: Vec::new(),
            },
        );
        it.status = status;
        it
    }

    #[test]
    fn rolling_window_pairs_steps_and_folds_older_work() {
        use loft_protocol::ToolKind;
        let turn = TurnId::new();
        // 6 paired steps: 5 completed (thought + tool) + 1 active thought.
        let mut items = Vec::new();
        for i in 0..5 {
            items.push(thought(&turn, &format!("Step {i}"), ItemStatus::Completed));
            items.push(tool(&turn, ToolKind::FileRead, ItemStatus::Completed));
        }
        items.push(thought(&turn, "Step 5", ItemStatus::InProgress));
        let work: Vec<usize> = (0..items.len()).collect();

        let units = build_work_units(&items, &work);
        assert_eq!(units.len(), 6);
        let stats = work_stats(&items, &work, &units);
        assert_eq!(stats.steps, 6);
        assert_eq!(stats.reads, 5);
        assert_eq!(stats.label().as_deref(), Some("6 steps · 5 reads"));

        let mut rows = Vec::new();
        let mut expanded = HashMap::new();
        push_work_rows(
            &mut rows,
            &items,
            &turn,
            units,
            true,
            false,
            &expanded,
            |_| false,
        );
        // 3 earlier steps folded into 1 WorkRollup + 3 recent WorkSteps.
        assert_eq!(rows.len(), 4);
        let rollup_key = match &rows[0] {
            Row::WorkRollup {
                key,
                steps,
                tools,
                expanded: exp,
            } => {
                assert_eq!(*steps, 3);
                assert_eq!(tools.len(), 3);
                assert!(!exp);
                key.clone()
            }
            other => panic!("expected WorkRollup, got {other:?}"),
        };
        assert!(matches!(
            rows[1],
            Row::WorkStep {
                reasoning: Some(6),
                active: false,
                first: true,
                last: false,
                ..
            }
        ));
        assert!(matches!(
            rows[2],
            Row::WorkStep {
                reasoning: Some(8),
                active: false,
                first: false,
                last: false,
                ..
            }
        ));
        assert!(matches!(
            rows[3],
            Row::WorkStep {
                reasoning: Some(10),
                active: true,
                first: false,
                last: true,
                ..
            }
        ));

        // Expanding the rollup puts all 6 steps on one continuous rail.
        expanded.insert(rollup_key, true);
        let mut open_rows = Vec::new();
        let units = build_work_units(&items, &work);
        push_work_rows(
            &mut open_rows,
            &items,
            &turn,
            units,
            true,
            false,
            &expanded,
            |_| false,
        );
        assert_eq!(open_rows.len(), 7);
        assert!(matches!(
            open_rows[0],
            Row::WorkRollup { expanded: true, .. }
        ));
        assert!(matches!(
            open_rows[1],
            Row::WorkStep {
                first: true,
                last: false,
                ..
            }
        ));
        assert!(matches!(
            open_rows[4],
            Row::WorkStep {
                first: false,
                last: false,
                ..
            }
        ));
        assert!(matches!(
            open_rows[6],
            Row::WorkStep {
                active: true,
                first: false,
                last: true,
                ..
            }
        ));
    }

    #[test]
    fn rolling_window_never_hides_steers_or_open_approvals() {
        use loft_protocol::ToolKind;
        let turn = TurnId::new();
        // [S0, S1, Steer, S2(approval), S3, S4, S5(live)]
        let items = vec![
            thought(&turn, "s0", ItemStatus::Completed),
            tool(&turn, ToolKind::Command, ItemStatus::Completed),
            thought(&turn, "s1", ItemStatus::Completed),
            said(&turn, "check this too"),
            thought(&turn, "s2", ItemStatus::Completed),
            tool(&turn, ToolKind::Command, ItemStatus::Completed), // index 5: open approval
            thought(&turn, "s3", ItemStatus::Completed),
            thought(&turn, "s4", ItemStatus::Completed),
            thought(&turn, "s5", ItemStatus::InProgress),
        ];
        let work: Vec<usize> = (0..items.len()).collect();
        let units = build_work_units(&items, &work);
        let mut rows = Vec::new();
        push_work_rows(
            &mut rows,
            &items,
            &turn,
            units,
            true,
            false,
            &HashMap::new(),
            |i| i == 5,
        );
        // S0+S1 roll up, Steer stays in place, S2 stays visible (open approval), then S3..S5.
        assert!(matches!(rows[0], Row::WorkRollup { steps: 2, .. }));
        assert!(matches!(rows[1], Row::Item(3)));
        assert!(matches!(
            rows[2],
            Row::WorkStep {
                reasoning: Some(4),
                first: true,
                last: false,
                ..
            }
        ));
        assert_eq!(rows.len(), 6);
    }

    #[test]
    fn finished_turn_does_not_add_rollup_when_opened() {
        let turn = TurnId::new();
        let items: Vec<Item> = (0..6)
            .map(|i| thought(&turn, &format!("s{i}"), ItemStatus::Completed))
            .collect();
        let work: Vec<usize> = (0..items.len()).collect();
        let units = build_work_units(&items, &work);
        let mut rows = Vec::new();
        push_work_rows(
            &mut rows,
            &items,
            &turn,
            units,
            false,
            false,
            &HashMap::new(),
            |_| false,
        );
        assert_eq!(rows.len(), 6);
        assert!(
            rows.iter()
                .all(|r| matches!(r, Row::WorkStep { active: false, .. }))
        );
    }

    #[test]
    fn live_work_updates_append_instead_of_splicing_earlier_rows() {
        let old = vec![
            Row::Item(0),
            Row::Work {
                turn_ix: 1,
                open: true,
                stats: WorkStats {
                    steps: 1,
                    reads: 1,
                    ..Default::default()
                },
            },
            Row::WorkStep {
                reasoning: Some(1),
                tools: vec![2],
                active: true,
                first: true,
                last: true,
            },
        ];
        let new = vec![
            Row::Item(0),
            Row::Work {
                turn_ix: 1,
                open: true,
                stats: WorkStats {
                    steps: 2,
                    reads: 1,
                    commands: 1,
                    ..Default::default()
                },
            },
            Row::WorkStep {
                reasoning: Some(1),
                tools: vec![2],
                active: false,
                first: true,
                last: false,
            },
            Row::WorkStep {
                reasoning: Some(3),
                tools: vec![4],
                active: true,
                first: false,
                last: true,
            },
        ];
        let plan = plan_row_sync(&old, &new, false, 2, Some(3), || None);
        assert_eq!(plan.splices, vec![(3..3, 1)]);
        assert_eq!(plan.remeasure, vec![1, 2]);
        assert_eq!(plan.restore_row, None);
    }

    #[test]
    fn rolling_window_shift_preserves_scrolled_up_step() {
        let key = ItemId("rollup:t1:1".into());
        let old = vec![
            Row::Item(0),
            Row::Work {
                turn_ix: 1,
                open: true,
                stats: WorkStats {
                    steps: 5,
                    ..Default::default()
                },
            },
            Row::WorkRollup {
                key: key.clone(),
                steps: 2,
                tools: vec![],
                expanded: false,
            },
            Row::WorkStep {
                reasoning: Some(3),
                tools: vec![],
                active: false,
                first: true,
                last: false,
            },
            Row::WorkStep {
                reasoning: Some(4),
                tools: vec![],
                active: false,
                first: false,
                last: false,
            },
            Row::WorkStep {
                reasoning: Some(5),
                tools: vec![],
                active: true,
                first: false,
                last: true,
            },
        ];
        // Step 3 rolls into the rollup and step 6 arrives; reader was on step 4 (row 4).
        let new = vec![
            Row::Item(0),
            Row::Work {
                turn_ix: 1,
                open: true,
                stats: WorkStats {
                    steps: 6,
                    ..Default::default()
                },
            },
            Row::WorkRollup {
                key,
                steps: 3,
                tools: vec![],
                expanded: false,
            },
            Row::WorkStep {
                reasoning: Some(4),
                tools: vec![],
                active: false,
                first: true,
                last: false,
            },
            Row::WorkStep {
                reasoning: Some(5),
                tools: vec![],
                active: false,
                first: false,
                last: false,
            },
            Row::WorkStep {
                reasoning: Some(6),
                tools: vec![],
                active: true,
                first: false,
                last: true,
            },
        ];
        let plan = plan_row_sync(&old, &new, false, 4, None, || None);
        assert_eq!(plan.restore_row, None);
        // Through the real list: still on step 4, and as far into it.
        use gpui_kit::{ListAlignment, ListOffset, ListState, px};
        let list = ListState::new(old.len(), ListAlignment::Top, px(0.));
        list.scroll_to(ListOffset {
            item_ix: 4,
            offset_in_item: px(120.),
        });
        for (range, count) in plan.splices {
            list.splice(range, count);
        }
        assert_eq!(list.item_count(), new.len());
        let top = list.logical_scroll_top();
        assert_eq!((top.item_ix, top.offset_in_item), (3, px(120.)));
    }

    #[test]
    fn removing_trailing_rows_while_scrolled_up_never_leaves_anchor_past_end() {
        let old = vec![Row::Item(0), Row::Item(1), Row::Pending];
        let new = vec![Row::Item(0), Row::Item(1)];
        let plan = plan_row_sync(&old, &new, false, 2, None, || None);
        assert_eq!(plan.splices, vec![(2..3, 0)]);
        assert_eq!(plan.restore_row, Some(1));
    }
}
