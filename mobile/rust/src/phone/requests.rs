//! What agents ask the user on all the connected machines: the approvals and questions their
//! threads wait on, for the banner that tells of a new one and the inbox that lists them all.
//! The hosts own the requests: one is gone once it is answered, on whichever device.
//! Closing its banner only hides that here and never sends an answer.

use std::rc::Rc;

use agent_chat_ui::store::{AppStore, request_in};
use gpui_kit::{Context, Entity, SharedString};
use loft_protocol::{DecisionKind, ForkKind, Request, RequestKind, RuntimeRequest, Thread, ThreadId};

use super::agents::{AgentWatch, MachineChat};
use crate::fleet::Fleet;
use crate::profiles::Place;

/// How far an approval sent from here got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
    Ready,
    Sending,
    Failed,
    /// Its host took the answer, and has yet to say that it waits no more.
    Answered,
}

/// A request of a thread of a machine online.
#[derive(Clone, PartialEq)]
pub(super) struct Waiting {
    /// Names it among the requests of every machine.
    pub key: SharedString,
    pub place: Place,
    /// The chat it is in, and its machine.
    pub source: SharedString,
    /// Its thread's title.
    pub title: SharedString,
    /// The title of the thread whose agent started its thread, which may answer it too.
    pub started_by: Option<SharedString>,
    /// What it asks, in a line.
    pub preview: SharedString,
    pub request: RuntimeRequest,
    pub state: State,
    /// Whether the user closed its banner, or let it pass.
    pub banner_closed: bool,
}

impl Waiting {
    pub fn thread(&self) -> &ThreadId {
        &self.request.thread_id
    }

    /// What kind of answer it takes.
    pub fn kind(&self) -> &'static str {
        match self.request.kind {
            RequestKind::Question => "Question",
            RequestKind::Plan => "Review plan",
            RequestKind::ToolApproval | RequestKind::FileChangeApproval => "Permission",
        }
    }

    /// What it asks, or how the approval sent from here goes.
    pub fn detail(&self) -> SharedString {
        match self.state {
            State::Failed => "Approval failed. Tap to review in chat.".into(),
            State::Sending => "Sending approval…".into(),
            State::Ready | State::Answered => self.preview.clone(),
        }
    }

    /// The approvals to offer beside it: none once one failed.
    pub fn offered(&self) -> impl Iterator<Item = DecisionKind> + '_ {
        approvals(&self.request).filter(|_| self.state != State::Failed)
    }
}

fn approvals(request: &RuntimeRequest) -> impl Iterator<Item = DecisionKind> + '_ {
    let permission = matches!(request.kind, RequestKind::ToolApproval | RequestKind::FileChangeApproval);
    [DecisionKind::AllowOnce, DecisionKind::AllowSession].into_iter()
        .filter(move |option| permission && request.options.contains(option))
}

fn summary(request: &RuntimeRequest) -> SharedString {
    let input = &request.detail["input"];
    let text = match request.kind {
        RequestKind::Question => request.detail["questions"][0]["question"].as_str(),
        RequestKind::Plan => None,
        RequestKind::FileChangeApproval => input["file_path"].as_str(),
        RequestKind::ToolApproval => input["command"].as_str(),
    };
    // The full command or question stays in chat. Don't lay out an entire
    // multi-line script for a single line of preview.
    let text = text.filter(|s| !s.trim().is_empty()).unwrap_or(&request.title);
    let mut chars = text.trim().chars();
    let mut line: String = chars.by_ref().take(160).map(|c| if c.is_control() {
        ' '
    } else {
        c
    }).collect();
    if chars.next().is_some() {
        line.push('…');
    }
    line.into()
}

/// The title of the thread of `threads` whose agent started `thread`, if one did.
fn started_by(thread: &Thread, threads: &[Thread]) -> Option<SharedString> {
    let parent = thread.parent.as_ref().filter(|parent| parent.kind == ForkKind::Spawned)?;
    threads.iter().find(|thread| thread.id == parent.thread_id).map(|parent| parent.title.clone().into())
}

/// The requests open on the machines online, the oldest first.
pub(super) struct Requests {
    fleet: Entity<Fleet>,
    agents: Entity<AgentWatch>,
    open: Vec<Rc<Waiting>>,
}

impl Requests {
    pub fn new(fleet: Entity<Fleet>, agents: Entity<AgentWatch>, cx: &mut Context<Self>) -> Self {
        cx.observe(&agents, |requests, _, cx| requests.refresh(cx)).detach();
        Self { fleet, agents, open: Vec::new() }
    }

    /// Those not answered from here, the oldest first.
    pub fn open(&self) -> impl Iterator<Item = &Rc<Waiting>> {
        self.open.iter().filter(|waiting| waiting.state != State::Answered)
    }

    pub fn get(&self, key: &SharedString) -> Option<&Rc<Waiting>> {
        self.open().find(|waiting| waiting.key == *key)
    }

    /// The request `key`, to change how it shows here.
    fn change(&mut self, key: &SharedString) -> Option<&mut Waiting> {
        self.open.iter_mut().find(|waiting| waiting.key == *key).map(Rc::make_mut)
    }

    /// Keep a stable order even if the hosts deliver snapshots in different orders. The
    /// requests of a machine reached in several ways are heard by the shortest one.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let chats = self.fleet.read(cx).chats().borrow();
        let agents = self.agents.read(cx);
        let mut open = Vec::new();
        let mut nearer: Vec<&AppStore> = Vec::new();
        for (machine, store) in agents.nearest(cx) {
            for request in store.pending_requests() {
                if nearer.iter().any(|store| store.workspace.thread(&request.thread_id).is_some()) {
                    continue;
                }
                let Some((thread, chat)) = MachineChat::of_id(machine, store, &request.thread_id) else {
                    continue;
                };
                let key = SharedString::from(format!("{}/{}", thread.id, request.id));
                let known = self.open.iter().find(|known| known.key == key);
                open.push(Rc::new(Waiting {
                    key,
                    place: chat.place,
                    source: chat.title.into(),
                    title: thread.title.clone().into(),
                    started_by: started_by(thread, &store.workspace.threads),
                    preview: summary(request),
                    request: request.clone(),
                    state: known.filter(|known| known.request == *request).map_or(State::Ready, |known| known.state),
                    banner_closed: known.is_some_and(|known| known.banner_closed) || chats.dismissed(request.id.as_str()),
                }));
            }
            nearer.push(store);
        }
        drop(chats);
        open.sort_by(|a, b| a.request.opened_at_ms.cmp(&b.request.opened_at_ms).then(a.key.cmp(&b.key)));
        if open != self.open {
            self.open = open;
            cx.notify();
        }
    }

    /// Answer the approval `key` with `decision`.
    pub fn approve(&mut self, key: &SharedString, decision: DecisionKind, cx: &mut Context<Self>) {
        let Some(waiting) = self.get(key).filter(|waiting| waiting.state == State::Ready) else {
            return;
        };
        let Some(store) = self.agents.read(cx).store(waiting.place.machine()).cloned() else {
            return;
        };
        // Recheck the live host and the exact options of the displayed request.
        if !approvals(&waiting.request).any(|offered| offered == decision) || !store.read(cx).pending_requests().any(|request| request == &waiting.request) {
            return;
        }
        let body = Request::RespondRequest {
            thread_id: waiting.request.thread_id.clone(), request_id: waiting.request.id.clone(), decision, reply: None,
        };
        if let Some(waiting) = self.change(key) {
            waiting.state = State::Sending;
        }
        let key = key.clone();
        cx.notify();
        request_in(&store, body, cx, move |requests, result, cx| {
            if let Some(waiting) = requests.change(&key).filter(|waiting| waiting.state == State::Sending) {
                waiting.state = if result.is_ok() {
                    State::Answered
                } else {
                    State::Failed
                };
                cx.notify();
            }
        });
    }

    /// Show no banner of the request `key` any more; the inbox still lists it.
    pub fn close_banner(&mut self, key: &SharedString, cx: &mut Context<Self>) {
        let Some(waiting) = self.change(key) else {
            return;
        };
        waiting.banner_closed = true;
        let (machine, request) = (waiting.place.machine().to_owned(), waiting.request.id.clone());
        if let Err(err) = self.fleet.read(cx).chats().borrow_mut().dismiss(&machine, request.as_str()) {
            tracing::warn!("couldn't save dismissed notification: {err:#}");
        }
        cx.notify();
    }
}
