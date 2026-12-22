//! What this side does with the tabs of a workspace of another machine, shown before
//! that machine answers.

use std::collections::HashMap;

use code_code_core::events::{DocumentId, FrontendId};
use code_code_core::workspace::{Command, Document, TabList};

/// The tab gestures of this side the other machine has not answered yet. Its updates
/// change the documents as it sent them, so [`TabGestures::take_back`] comes before one
/// and [`TabGestures::show`] after.
#[derive(Default)]
pub(super) struct TabGestures {
    /// The gestures, by their serial, naming documents by id.
    pending: Vec<(u64, Command)>,
    last: u64,
    /// The tabs as the other machine sent them, while gestures show on them.
    sent: Option<TabList<DocumentId>>,
    /// The documents the gestures closed.
    closed: Vec<Document>,
}

impl TabGestures {
    pub(super) fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// Wait for the answer to `gesture`: the serial it is known by.
    pub(super) fn add(&mut self, gesture: Command) -> u64 {
        self.last += 1;
        self.pending.push((self.last, gesture));
        self.last
    }

    pub(super) fn answered(&mut self, serial: u64) {
        self.pending.retain(|(pending, _)| *pending != serial);
    }

    /// Wait for no answer any more: the tabs stay as they show.
    pub(super) fn clear(&mut self) {
        self.pending.clear();
        self.sent = None;
        self.closed.clear();
    }

    /// Move the buffers of `docs` back into wire order to take an update. This keeps
    /// switching and closing cheap even when the editors contain large files.
    pub(super) fn take_back(&mut self, docs: &mut TabList<Document>) {
        let Some(order) = self.sent.take() else {
            return;
        };
        let mut pool: HashMap<_, _> = std::mem::take(docs).into_items().chain(self.closed.drain(..)).map(|doc| (doc.id(), doc)).collect();
        *docs = order.map(|id| pool.remove(id).expect("pending tab buffer"));
    }

    /// Show the gestures on `docs`, which are in wire order; `frontend` is who this
    /// machine is to the other one.
    pub(super) fn show(&mut self, docs: &mut TabList<Document>, frontend: Option<FrontendId>) {
        if self.pending.is_empty() {
            return;
        }
        self.sent = Some(docs.map(Document::id));
        for (_, gesture) in &self.pending {
            match *gesture {
                Command::CloseDocument { id, unsaved } => {
                    let closes = |doc: &Document| !doc.is_dirty() || frontend.is_some_and(|origin| doc.check_close(unsaved, origin).is_ok());
                    if let Some(ix) = docs.position(|doc| doc.id() == id && closes(doc)) {
                        self.closed.push(docs.remove(ix).unwrap());
                    }
                }
                Command::CloseOthers { id } => {
                    for ix in (0..docs.len()).rev() {
                        if docs[ix].id() != id && !docs[ix].is_dirty() {
                            self.closed.push(docs.remove(ix).unwrap());
                        }
                    }
                    if let Some(ix) = docs.position(|doc| doc.id() == id) {
                        docs.activate(ix);
                    }
                }
                Command::ActivateById { id, .. } => {
                    if let Some(ix) = docs.position(|doc| doc.id() == id) {
                        docs.activate(ix);
                    }
                }
                Command::MoveById { id, to } => {
                    if let Some(ix) = docs.position(|doc| doc.id() == id) {
                        docs.move_item(ix, to);
                    }
                }
                _ => unreachable!("only gestures of tabs wait here"),
            }
        }
    }
}
