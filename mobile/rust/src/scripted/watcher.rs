//! A client of a scripted host for tests, watching its conversation as the
//! host has it, and answering its approval as another device would.

use std::time::Duration;

use loft_client::model::ThreadModel;
use loft_client::{Client, ClientEvent};
use loft_protocol::{ClientKind, DecisionKind, ItemBody, Request, RequestId, RequestStatus, ThreadId, Topic, TurnStatus};
use tokio::sync::mpsc::UnboundedReceiver;

use super::{BUILD, ScriptedHost};

/// How long the thread may stay the same before a test gives up.
const PATIENCE: Duration = Duration::from_secs(20);

/// A client of a scripted host, watching its conversation.
pub(crate) struct Watcher {
    client: Client,
    events: UnboundedReceiver<ClientEvent>,
    thread_id: ThreadId,
    sub: u64,
    model: Option<ThreadModel>,
    /// The streamed pieces of text that came in.
    pub(crate) deltas: usize,
}

impl Watcher {
    /// A watcher of `host`'s conversation.
    pub(crate) async fn of(host: &ScriptedHost) -> Self {
        let (client, events) = agent_chat_connect::connect(&host.place(), ClientKind::LocalUi, BUILD).await.unwrap();
        let thread_id = agent_chat_connect::latest_thread(&client, host.dir(), host.agent()).await.unwrap();
        let sub = client.subscribe(Topic::Thread(thread_id.clone()));
        Self { client, events, thread_id, sub, model: None, deltas: 0 }
    }

    /// The conversation's thread.
    pub(crate) fn thread_id(&self) -> &ThreadId {
        &self.thread_id
    }

    /// The thread once `done` holds for it.
    pub(crate) async fn until(&mut self, done: impl Fn(&ThreadModel) -> bool) -> &ThreadModel {
        while !self.model.as_ref().is_some_and(&done) {
            let event = tokio::time::timeout(PATIENCE, self.events.recv()).await.expect("the thread stopped changing").expect("the connection ended");
            match (event, &mut self.model) {
                (ClientEvent::Snapshot { sub_id, snapshot }, _) if sub_id == self.sub => {
                    self.model = ThreadModel::from_snapshot(snapshot);
                }
                (ClientEvent::Event { sub_id, event }, Some(model)) if sub_id == self.sub => {
                    model.apply_event(&event);
                }
                (ClientEvent::Delta { sub_id, delta }, Some(model)) if sub_id == self.sub => {
                    self.deltas += 1;
                    model.apply_delta(&delta);
                }
                _ => {}
            }
        }
        self.model.as_ref().unwrap()
    }

    pub(crate) async fn send(&mut self, text: &str) {
        self.client.request(Request::SendMessage {
            thread_id: self.thread_id.clone(), text: text.into(), attachments: vec![],
        }).await.unwrap();
    }

    /// Answer the approval the thread waits for with `decision`, and wait
    /// for the turn to end.
    pub(crate) async fn decide(&mut self, decision: DecisionKind) -> &ThreadModel {
        let model = self.until(|model| open_request(model).is_some()).await;
        let request_id = open_request(model).unwrap();
        self.deltas = 0;
        let answer = Request::RespondRequest { thread_id: self.thread_id.clone(), request_id, decision, reply: None };
        self.client.request(answer).await.unwrap();
        self.until(ended).await
    }
}

/// Whether the last turn of `model` ended.
pub(crate) fn ended(model: &ThreadModel) -> bool {
    model.turns.last().is_some_and(|turn| turn.status != TurnStatus::Running)
}

/// The approval `model` waits for, if any.
pub(crate) fn open_request(model: &ThreadModel) -> Option<RequestId> {
    model.requests.iter().find(|request| request.status == RequestStatus::Open).map(|request| request.id.clone())
}

/// What the agent said last in `model`.
pub(crate) fn last_said(model: &ThreadModel) -> &str {
    model.items.iter().rev().find_map(|item| match &item.body {
        ItemBody::AssistantMessage { text } => Some(text.as_str()),
        _ => None,
    }).unwrap_or_default()
}
