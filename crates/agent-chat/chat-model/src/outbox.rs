//! What the user wrote and the host has not confirmed yet: it shows in the conversation at
//! once, waits here while the machine cannot be reached, survives a restart of the program,
//! and goes to its host in the order it was written, under a name by which the host takes it
//! once however often it is sent.

mod disk;
#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::collections::HashSet;
use std::io;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use loft_client::model::ThreadModel;
use loft_protocol::{Attachment, Delivery, ErrorBody, ErrorCode, Event, Item, ItemBody, ItemStatus, MessageId, Request, Response, Thread, ThreadId, ThreadWorkspace};
use serde::{Deserialize, Serialize};

use crate::active::now_ms;
use crate::items::is_written;
use disk::{Disk, Found};

/// How often a program looks for what another that ended left unsent ([`Outbox::take_left`]).
pub const LOOK_EVERY: Duration = Duration::from_secs(10);

/// The checks beside a message of the user's: how far it is on its way to the agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Checks {
    /// It is still here.
    None,
    /// One grey check: it was sent.
    One,
    /// Two grey checks: the machine has it.
    Two,
    /// Two blue checks: the agent took it.
    Blue,
}

impl Checks {
    /// Those of the message `item` of a conversation, which says `text`; `None` for one that
    /// code-code wrote by itself.
    pub fn of(item: &Item, text: &str) -> Option<Self> {
        is_written(text).then_some(match item.status {
            ItemStatus::Completed => Self::Blue,
            ItemStatus::InProgress | ItemStatus::Failed | ItemStatus::Declined => Self::Two,
        })
    }

    /// What they say, for people.
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "Not sent yet",
            Self::One => "Sent",
            Self::Two => "Reached the machine",
            Self::Blue => "The agent has it",
        }
    }
}

/// How a message the host has not confirmed yet stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Standing {
    /// It goes by itself, once the machine is connected and those written before it went.
    Waiting,
    /// It goes once the workspace chosen for its thread is ready.
    Held,
    /// It was sent, and the machine has not confirmed it.
    Sent,
    /// The machine has it, and its conversation does not show it yet.
    Arrived,
    /// The connection ended before a machine too old to know messages by name confirmed it:
    /// only the user can tell whether to send it again.
    Unsure,
    /// The host refused it, for this reason.
    Refused(String),
}

impl Standing {
    pub fn checks(&self) -> Checks {
        match self {
            Self::Waiting | Self::Held | Self::Unsure | Self::Refused(_) => Checks::None,
            Self::Sent => Checks::One,
            Self::Arrived => Checks::Two,
        }
    }

    /// What it says, for people.
    pub fn label(&self) -> String {
        match self {
            Self::Waiting => "Not sent yet: it goes by itself as soon as the machine answers".into(),
            Self::Held => "Not sent yet: it goes once the thread's workspace is ready".into(),
            Self::Sent | Self::Arrived => self.checks().label().into(),
            Self::Unsure => "The connection was lost while it was sent, so it may have arrived. Look in the conversation before you send it again".into(),
            Self::Refused(reason) => format!("Not sent: {reason}"),
        }
    }

    /// Whether the user has to say what becomes of it.
    pub fn needs_user(&self) -> bool {
        matches!(self, Self::Unsure | Self::Refused(_))
    }
}

/// How far a message is, as the disk keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
enum State {
    Waiting {
        /// It was sent under its name and not answered: the host may have it.
        tried: bool,
    },
    Held,
    Unsure,
    Refused {
        reason: String,
        tried: bool,
    },
}

/// How far a message is in this run of the program.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Stage {
    #[default]
    Here,
    /// A courier waits for its answer.
    Sent {
        /// An earlier attempt was not answered.
        again: bool,
        /// The revision of where the thread works that went with it.
        revision: Option<u64>,
    },
    Arrived(Told),
}

/// How the conversation of a message that arrived comes to show it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Told {
    /// The host is still to tell of it.
    Later,
    /// The conversation was asked for after it arrived: it comes with it in it.
    WithTheWhole,
    /// The host had it before: a conversation that is up to date shows it, if only among its
    /// older turns.
    Before,
}

/// Where a message's thread worked when it was written: a host refuses it once the thread
/// was moved elsewhere.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Place {
    /// `None` when the host counts no revisions for the thread.
    revision: Option<u64>,
    /// The thread's own worktree was still to be made, which is no move.
    makes_worktree: bool,
}

impl Place {
    fn of(thread: Option<&Thread>) -> Self {
        let Some(thread) = thread.filter(|thread| thread.workspace_revision > 0) else {
            return Self::default();
        };
        let makes_worktree = matches!(thread.workspace, ThreadWorkspace::NewWorktree { .. } | ThreadWorkspace::Released { .. });
        Self { revision: Some(thread.workspace_revision), makes_worktree }
    }

    /// The revision to send with the message, its `thread` standing as it does now.
    fn revision_for(&self, thread: &Thread) -> Option<u64> {
        let was_made = self.makes_worktree && thread.private_created && matches!(thread.workspace, ThreadWorkspace::Worktree { .. });
        self.revision.map(|revision| if was_made && thread.workspace_revision == revision + 1 { revision + 1 } else { revision })
    }
}

/// A message the host has not confirmed yet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Unsent {
    pub id: MessageId,
    pub thread: ThreadId,
    pub text: String,
    pub delivery: Delivery,
    pub written_at_ms: i64,
    place: Place,
    state: State,
    #[serde(skip)]
    stage: Stage,
    #[serde(skip)]
    pub files: Rc<Vec<Attachment>>,
}

impl Unsent {
    pub fn standing(&self) -> Standing {
        match (self.stage, &self.state) {
            (Stage::Sent { .. }, _) => Standing::Sent,
            (Stage::Arrived(_), _) => Standing::Arrived,
            (Stage::Here, State::Waiting { .. }) => Standing::Waiting,
            (Stage::Here, State::Held) => Standing::Held,
            (Stage::Here, State::Unsure) => Standing::Unsure,
            (Stage::Here, State::Refused { reason, .. }) => Standing::Refused(reason.clone()),
        }
    }

    /// Whether it stands as `other`, itself at another time, does.
    pub fn stands_as(&self, other: &Self) -> bool {
        self.id == other.id && self.stage == other.stage && self.state == other.state
    }

    /// Whether the host may have it under its name.
    fn was_tried(&self) -> bool {
        matches!(self.state, State::Waiting { tried: true } | State::Refused { tried: true, .. })
    }

    /// Whether the user may change it: not one that may reach the agent as it is.
    pub fn is_editable(&self) -> bool {
        self.stage == Stage::Here && !self.was_tried()
    }

    /// Whether the user may delete it here.
    pub fn is_droppable(&self) -> bool {
        self.stage == Stage::Here
    }

    fn is_due(&self) -> bool {
        self.stage == Stage::Here && matches!(self.state, State::Waiting { .. })
    }

    /// The request that has the host take it once, whatever its agent does.
    fn request(&self, workspace_revision: Option<u64>) -> Request {
        Request::DeliverMessage {
            thread_id: self.thread.clone(),
            message_id: self.id.clone(),
            delivery: self.delivery,
            workspace_revision,
            text: self.text.clone(),
            attachments: self.files.to_vec(),
        }
    }

    /// The request for a host too old to know messages by name.
    fn unnamed_request(&self, delivery: Delivery, revision: Option<u64>) -> Request {
        let (thread_id, text, attachments) = (self.thread.clone(), self.text.clone(), self.files.to_vec());
        match (delivery, revision) {
            (Delivery::Queue, _) => Request::Enqueue { thread_id, text, attachments },
            (Delivery::Steer, _) => Request::Steer { thread_id, text, attachments },
            (Delivery::NextTurn, Some(workspace_revision)) => Request::SendMessageAt { thread_id, text, attachments, workspace_revision },
            (Delivery::NextTurn, None) => Request::SendMessage { thread_id, text, attachments },
        }
    }
}

/// The messages a program's chats wrote that their hosts have not confirmed, in the order
/// written. Its chats and what watches their hosts share it: whichever is connected to a
/// message's host sends it.
#[derive(Clone, Default)]
pub struct Outbox(Rc<RefCell<Kept>>);

#[derive(Default)]
struct Kept {
    messages: Vec<Unsent>,
    /// `None` for one kept as long as the program runs.
    disk: Option<Disk>,
    /// What the disk could not keep or read, until the user is told.
    trouble: Option<String>,
    /// Counts the changes.
    revision: u64,
}

impl Kept {
    fn find(&mut self, id: &MessageId) -> Option<&mut Unsent> {
        self.messages.iter_mut().find(|message| message.id == *id)
    }

    /// Have the messages `found` on the disk too, in the order written; whether there is
    /// anything to show for it.
    fn add(&mut self, found: Found) -> bool {
        let Found { messages, unreadable } = found;
        if messages.is_empty() && unreadable.is_empty() {
            return false;
        }
        if let Some(path) = unreadable.first() {
            self.trouble = Some(format!("Couldn't read {} unsent messages kept on disk, among them {}", unreadable.len(), path.display()));
        }
        self.messages.extend(messages);
        self.messages.sort_by(|a, b| a.id.cmp(&b.id));
        self.revision += 1;
        true
    }

    fn note(&mut self, saved: io::Result<()>) {
        if let Err(error) = saved {
            self.trouble = Some(format!("Couldn't keep your message on disk: {error}"));
        }
    }

    fn save(&mut self, id: &MessageId) {
        let message = self.messages.iter().find(|message| message.id == *id);
        if let (Some(disk), Some(message)) = (&mut self.disk, message) {
            let saved = disk.save(message);
            self.note(saved);
        }
    }

    fn erase(&mut self, id: &MessageId) {
        if let Some(disk) = &mut self.disk {
            let erased = disk.erase(id);
            self.note(erased);
        }
    }

    /// Have the message `id` be in `state`, on the disk too.
    fn set(&mut self, id: &MessageId, state: State) {
        if let Some(message) = self.find(id) {
            message.state = state;
            self.revision += 1;
            self.save(id);
        }
    }

    /// Have the message `id` be at `stage`.
    fn bring(&mut self, id: &MessageId, stage: Stage) {
        if let Some(message) = self.find(id) {
            message.stage = stage;
            self.revision += 1;
        }
    }

    /// Let go of the messages `is_over` holds for; whether there were any.
    fn remove(&mut self, is_over: impl Fn(&Unsent) -> bool) -> bool {
        let over: Vec<MessageId> = self.messages.iter().filter(|message| is_over(message)).map(|message| message.id.clone()).collect();
        for id in &over {
            self.erase(id);
        }
        self.messages.retain(|message| !over.contains(&message.id));
        self.revision += u64::from(!over.is_empty());
        !over.is_empty()
    }
}

impl Outbox {
    /// The one kept in the folder `dir`, with what earlier runs left there unsent. Another
    /// program that runs meanwhile keeps its own messages in it. When the folder cannot be
    /// used, the messages are kept as long as the program runs, and the user is told.
    pub fn open(dir: &Path) -> Self {
        let kept = match Disk::open(dir) {
            Ok((disk, found)) => {
                let mut kept = Kept { disk: Some(disk), ..Kept::default() };
                kept.add(found);
                kept
            }
            Err(error) => Kept { trouble: Some(format!("Messages not sent yet are not kept after code-code closes: {}: {error}", dir.display())), ..Kept::default() },
        };
        Self(Rc::new(RefCell::new(kept)))
    }

    /// Take over what programs that ended since left unsent: another code-code, or this one's
    /// last run, whose box may not have been free yet when this one started. Whether anything
    /// was.
    pub fn take_left(&self) -> bool {
        let mut kept = self.0.borrow_mut();
        let Some(Ok(found)) = kept.disk.as_mut().map(Disk::take_left) else {
            return false;
        };
        kept.add(found)
    }

    /// Counts the changes of what it holds.
    pub fn revision(&self) -> u64 {
        self.0.borrow().revision
    }

    /// The messages to `thread`, in the order written.
    pub fn of(&self, thread: &ThreadId) -> Vec<Unsent> {
        self.0.borrow().messages.iter().filter(|message| message.thread == *thread).cloned().collect()
    }

    /// Whether `draft`, kept by the host of what was typed in `thread`, is of a message
    /// written since: the host heard no more once the connection ended.
    pub fn says(&self, thread: &ThreadId, draft: &str) -> bool {
        self.0.borrow().messages.iter().any(|message| message.thread == *thread && message.text.starts_with(draft.trim()))
    }

    pub fn get(&self, id: &MessageId) -> Option<Unsent> {
        self.0.borrow_mut().find(id).cloned()
    }

    /// What the disk could not keep or read, once.
    pub fn take_trouble(&self) -> Option<String> {
        self.0.borrow_mut().trouble.take()
    }

    /// The user wrote `text`, with `files`, in the thread `id`, which stands as `thread`
    /// says: it goes as `delivery` says, once the thread's workspace is ready when that `is_moving`.
    pub fn write(&self, id: &ThreadId, thread: Option<&Thread>, is_moving: bool, text: String, files: Vec<Attachment>, delivery: Delivery) -> MessageId {
        let state = if is_moving { State::Held } else { State::Waiting { tried: false } };
        let message = Unsent {
            id: MessageId::new(),
            thread: id.clone(),
            text,
            delivery,
            written_at_ms: now_ms(),
            place: Place::of(thread),
            state,
            stage: Stage::Here,
            files: Rc::new(files),
        };
        let name = message.id.clone();
        let mut kept = self.0.borrow_mut();
        kept.messages.push(message);
        kept.revision += 1;
        kept.save(&name);
        name
    }

    /// The workspace of `thread` was chosen, or could not be, for the reason given: what
    /// was held for it goes now, or waits for the user.
    pub fn workspace_chosen(&self, id: &ThreadId, chosen: Result<Option<&Thread>, &str>) {
        let mut kept = self.0.borrow_mut();
        let held: Vec<MessageId> = kept.messages.iter().filter(|message| message.thread == *id && message.state == State::Held).map(|message| message.id.clone()).collect();
        for name in held {
            let state = match chosen {
                Ok(_) => State::Waiting { tried: false },
                Err(reason) => State::Refused { reason: reason.to_owned(), tried: false },
            };
            if let (Some(message), Ok(thread)) = (kept.find(&name), chosen) {
                message.place = Place::of(thread);
            }
            kept.set(&name, state);
        }
    }

    /// The user has the message `id`, refused or of unknown fate, sent again, to its thread
    /// as it stands now.
    pub fn send_again(&self, id: &MessageId, thread: Option<&Thread>) {
        let mut kept = self.0.borrow_mut();
        let Some(message) = kept.find(id).filter(|message| message.standing().needs_user()) else {
            return;
        };
        let tried = message.was_tried();
        message.place = Place::of(thread);
        kept.set(id, State::Waiting { tried });
    }

    /// Take the message `id` out, to be written anew.
    pub fn take_to_edit(&self, id: &MessageId) -> Option<Unsent> {
        let message = self.get(id).filter(Unsent::is_editable)?;
        self.0.borrow_mut().remove(|message| message.id == *id);
        Some(message)
    }

    /// The user deletes the message `id`.
    pub fn drop_message(&self, id: &MessageId) {
        self.0.borrow_mut().remove(|message| message.id == *id && message.is_droppable());
    }

    /// The thread `id` is gone for good, and with it what was written in it.
    pub fn forget(&self, id: &ThreadId) -> bool {
        self.0.borrow_mut().remove(|message| message.thread == *id)
    }

    /// The host told that it has the messages `named`: they show as it keeps them. Whether
    /// any was among those here.
    pub fn told<'a>(&self, named: impl IntoIterator<Item = &'a MessageId>) -> bool {
        let mut kept = self.0.borrow_mut();
        if kept.messages.is_empty() {
            return false;
        }
        let named: HashSet<&MessageId> = named.into_iter().collect();
        kept.remove(|message| named.contains(&message.id))
    }

    /// The conversation of `thread` was asked for: it comes with what arrived until now.
    pub fn conversation_asked(&self, thread: &ThreadId) {
        let arrived = |message: &&mut Unsent| message.thread == *thread && message.stage == Stage::Arrived(Told::Later);
        for message in self.0.borrow_mut().messages.iter_mut().filter(arrived) {
            message.stage = Stage::Arrived(Told::WithTheWhole);
        }
    }

    /// The conversation asked for came as `model`: it shows all that arrived before it was
    /// asked for. Whether messages here are over.
    pub fn conversation_came(&self, model: &ThreadModel) -> bool {
        let named = self.told(named_in(model));
        let whole = self.0.borrow_mut().remove(|message| message.thread == model.thread.id && message.stage == Stage::Arrived(Told::WithTheWhole));
        self.conversation_is_current(&model.thread.id) || named || whole
    }

    /// The conversation of `thread` is as the host has it now: it shows what the host had
    /// before. Whether messages here are over.
    pub fn conversation_is_current(&self, thread: &ThreadId) -> bool {
        self.0.borrow_mut().remove(|message| message.thread == *thread && message.stage == Stage::Arrived(Told::Before))
    }
}

/// The messages `model` shows, or had taken out of its queue, by their names.
fn named_in(model: &ThreadModel) -> impl Iterator<Item = &MessageId> {
    let said = model.items.iter().filter_map(|item| name_of(&item.body));
    let queued = model.queue.iter().filter_map(|message| message.message_id.as_ref());
    said.chain(queued).chain(&model.thread.dropped_messages)
}

fn name_of(body: &ItemBody) -> Option<&MessageId> {
    match body {
        ItemBody::UserMessage { message_id, .. } => message_id.as_ref(),
        _ => None,
    }
}

/// The messages the host tells with `event` that it has, by their names.
pub fn named_by(event: &Event) -> Vec<&MessageId> {
    match event {
        Event::ItemUpserted { item } => name_of(&item.body).into_iter().collect(),
        Event::QueueUpdated { queue, .. } => queue.iter().filter_map(|message| message.message_id.as_ref()).collect(),
        Event::ThreadUpdated { thread } => thread.dropped_messages.iter().collect(),
        _ => Vec::new(),
    }
}

/// Takes the messages of the outbox to one host, over one client of it: one of each thread
/// at a time, so that they arrive in the order written.
pub struct Courier {
    outbox: Outbox,
    /// Those sent and not answered.
    carries: HashSet<MessageId>,
    /// Whether the host takes messages by name, as far as this connection showed.
    knows_names: bool,
}

/// The client goes away.
impl Drop for Courier {
    fn drop(&mut self) {
        self.leave();
    }
}

impl Courier {
    pub fn sharing(outbox: Outbox) -> Self {
        Self { outbox, carries: HashSet::new(), knows_names: true }
    }

    pub fn outbox(&self) -> &Outbox {
        &self.outbox
    }

    /// The client is connected again, to a host that may be another version.
    pub fn connected(&mut self) {
        self.knows_names = true;
    }

    /// The client goes away, and the answers it waits for reach nobody: what it carried is
    /// for another courier to send. Whether there was any.
    pub fn leave(&mut self) -> bool {
        let carried = std::mem::take(&mut self.carries);
        for id in &carried {
            self.is_back(id);
        }
        !carried.is_empty()
    }

    /// The next message to send to the host, which has `threads`, with what to ask of it;
    /// [`Self::answered`] is to hear how it ended.
    pub fn next(&mut self, threads: &[Thread]) -> Option<(MessageId, Request)> {
        let mut kept = self.outbox.0.borrow_mut();
        let mut busy: HashSet<&ThreadId> = kept.messages.iter().filter(|message| matches!(message.stage, Stage::Sent { .. })).map(|message| &message.thread).collect();
        let (id, thread) = kept.messages.iter().filter(|message| message.is_due()).find_map(|message| {
            let thread = threads.iter().find(|thread| thread.id == message.thread)?;
            busy.insert(&message.thread).then(|| (message.id.clone(), thread))
        })?;
        let message = kept.find(&id)?;
        // A host that does not know the name cannot say whether it took the message before.
        if !self.knows_names && message.was_tried() {
            kept.set(&id, State::Unsure);
            drop(kept);
            return self.next(threads);
        }
        let revision = message.place.revision_for(thread);
        let stage = Stage::Sent { again: message.was_tried(), revision };
        let (request, state) = match self.knows_names {
            true => (message.request(revision), State::Waiting { tried: true }),
            false => (message.unnamed_request(message.delivery, revision), State::Unsure),
        };
        kept.bring(&id, stage);
        kept.set(&id, state);
        self.carries.insert(id.clone());
        Some((id, request))
    }

    /// The host answered what was asked of it for the message `id`, or the connection ended
    /// before; what to ask of it next for the same message, if it is not over.
    pub fn answered(&mut self, id: &MessageId, answer: Result<Response, ErrorBody>) -> Option<Request> {
        let mut kept = self.outbox.0.borrow_mut();
        let Some(message) = kept.find(id) else {
            self.carries.remove(id);
            return None;
        };
        let by_name = matches!(message.state, State::Waiting { .. });
        let (again, revision) = match message.stage {
            Stage::Sent { again, revision } => (again, revision),
            Stage::Here | Stage::Arrived(_) => (false, None),
        };
        let next = match answer {
            Ok(answer) if by_name => {
                let told = if answer == Response::TakenBefore { Told::Before } else { Told::Later };
                kept.bring(id, Stage::Arrived(told));
                kept.erase(id);
                self.carries.remove(id);
                return None;
            }
            Ok(_) => {
                kept.remove(|message| message.id == *id);
                None
            }
            Err(error) if is_disconnected(&error) => None,
            Err(error) if by_name && error.code == ErrorCode::Unsupported => {
                self.knows_names = false;
                let request = (!again).then(|| message.unnamed_request(message.delivery, revision));
                kept.set(id, State::Unsure);
                request
            }
            Err(error) if !by_name && has_to_queue(&error) => Some(message.unnamed_request(Delivery::Queue, None)),
            Err(error) => {
                let tried = by_name && error.code == ErrorCode::Internal;
                kept.set(id, State::Refused { reason: error.message, tried });
                None
            }
        };
        drop(kept);
        if next.is_none() {
            self.carries.remove(id);
            self.is_back(id);
        }
        next
    }

    /// Nobody waits any more for the answer about the message `id`.
    fn is_back(&self, id: &MessageId) {
        self.outbox.0.borrow_mut().bring(id, Stage::Here);
    }
}

/// Whether `error` is the client's own, for a request the connection ended before the answer of.
fn is_disconnected(error: &ErrorBody) -> bool {
    error.code == ErrorCode::Internal && error.message == "disconnected from agentloftd"
}

/// Whether a host that does not queue such a message by itself refused it with `error` for a
/// turn that runs, which it waits for in the queue.
fn has_to_queue(error: &ErrorBody) -> bool {
    let for_a_turn = ["a turn is already running in this thread", "this agent can't take a message mid-turn; it will be sent when the turn ends"];
    error.code == ErrorCode::Conflict && for_a_turn.contains(&error.message.as_str())
}
