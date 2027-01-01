//! What the user says in a thread and answers its agent, and what they do with its turns.

use agent_chat_model::asides;
use agent_chat_model::outbox::{Outbox, Standing, Unsent};
use loft_protocol::{Attachment, DecisionKind, ErrorCode, FsRoot, HarnessId, ItemId, MessageId, Request, RequestId, RequestReply, Response, ThreadId, ThreadStatus, Topic, TurnId};

use super::{Store, StoreEvent};

#[cfg(test)]
mod tests;

/// A message on its way out of the composer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outgoing {
    pub text: String,
    pub files: Vec<Attachment>,
}

impl Outgoing {
    fn is_empty(&self) -> bool {
        self.text.is_empty() && self.files.is_empty()
    }
}

/// How the text of the composer goes to the agent while a turn runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// After the turn that runs.
    Queued,
    /// Into the turn that runs.
    Steering,
}

impl Store {
    /// Whether a turn of the thread `id` runs.
    pub fn is_running(&self, id: &ThreadId) -> bool {
        self.conversation(id).and_then(|conversation| conversation.model.as_ref()).is_some_and(|model| model.running_turn().is_some())
    }

    /// The user wrote `message` in the thread `id`: it shows there at once, and goes as the
    /// thread's next turn, or as `delivery` says while one runs, as soon as the host can be
    /// reached. When nothing can go to the thread as it stands, it waits in
    /// [`Self::take_unsent`], so nothing typed is lost.
    pub fn send(&mut self, id: ThreadId, message: Outgoing, delivery: Delivery) {
        let delivery = match delivery {
            _ if !self.is_running(&id) => loft_protocol::Delivery::NextTurn,
            Delivery::Queued => loft_protocol::Delivery::Queue,
            Delivery::Steering => loft_protocol::Delivery::Steer,
        };
        self.write(id, message, delivery);
    }

    fn write(&mut self, id: ThreadId, message: Outgoing, delivery: loft_protocol::Delivery) {
        if let Some(why) = self.held_back(&id) {
            self.fail(why);
            return self.give_back(id, message);
        }
        self.write_anyway(id, message, delivery);
    }

    /// As [`Self::write`], in a thread that need not be the one selected, nor its workspace
    /// open yet.
    fn write_anyway(&mut self, id: ThreadId, message: Outgoing, delivery: loft_protocol::Delivery) {
        self.outbox().write(&id, self.thread(&id), self.moving.contains(&id), message.text, message.files, delivery);
        self.send_waiting();
    }

    pub(super) fn outbox(&self) -> &Outbox {
        self.courier.outbox()
    }

    /// The messages written in the thread `id` that its host has not confirmed, and what
    /// counts their changes.
    pub fn written(&self, id: &ThreadId) -> (Vec<Unsent>, u64) {
        (self.outbox().of(id), self.outbox().revision())
    }

    /// Follow what the other chats of the program did with the messages not confirmed: to be
    /// called whenever something happened.
    pub fn follow_outbox(&mut self) {
        if self.outbox_seen == self.outbox().revision() {
            return;
        }
        for (id, conversation) in &self.conversations {
            if conversation.is_current {
                self.outbox().conversation_is_current(id);
            }
        }
        if self.selected.is_some()
            && let Some(trouble) = self.outbox().take_trouble()
        {
            self.fail(trouble);
        }
        self.send_waiting();
        self.outbox_seen = self.outbox().revision();
    }

    /// Send the messages that wait for this host, the first of each thread.
    pub(super) fn send_waiting(&mut self) {
        while self.client.is_some()
            && self.knows_threads
            && let Some((id, request)) = self.courier.next(&self.workspace.threads)
        {
            self.send_unsent(id, request);
        }
    }

    /// Ask `request` of the host for the message `id`, and what it takes after that.
    fn send_unsent(&self, id: MessageId, request: Request) {
        self.request_result(request, move |store, answer| match store.courier.answered(&id, answer) {
            Some(next) => store.send_unsent(id, next),
            None => {
                if let Some(Standing::Refused(reason)) = store.outbox().get(&id).map(|message| message.standing()) {
                    store.fail(format!("Your message was not sent: {reason}"));
                }
                store.send_waiting();
            }
        });
    }

    /// Send the message `id`, not sent or of unknown fate, again.
    pub fn send_again(&mut self, id: &MessageId) {
        let Some(message) = self.outbox().get(id) else {
            return;
        };
        if let Some(why) = self.held_back(&message.thread) {
            return self.fail(why);
        }
        self.outbox().send_again(id, self.thread(&message.thread));
        self.send_waiting();
    }

    /// Delete the message `id`, which is still here.
    pub fn drop_unsent(&self, id: &MessageId) {
        self.outbox().drop_message(id);
    }

    /// Take the message `id`, which is still here, out to change it.
    pub fn take_to_edit(&self, id: &MessageId) -> Option<Outgoing> {
        let message = self.outbox().take_to_edit(id)?;
        Some(Outgoing { text: message.text, files: message.files.to_vec() })
    }

    /// The text of the thread `id` its host keeps, as it was typed last and not sent.
    pub fn saved_draft(&self, id: &ThreadId) -> Option<&str> {
        self.thread(id)?.draft_text().filter(|draft| !self.outbox().says(id, draft))
    }

    fn give_back(&mut self, id: ThreadId, message: Outgoing) {
        self.unsent.entry(id.clone()).or_default().push(message);
        self.ask(StoreEvent::Unsent(id));
    }

    /// The messages to `id` that could not be sent as it stood.
    pub fn take_unsent(&mut self, id: &ThreadId) -> Vec<Outgoing> {
        self.unsent.remove(id).unwrap_or_default()
    }

    /// Save what is typed in the thread `thread_id` and not sent. Without a connection it is
    /// only kept in the composer.
    pub fn set_draft(&self, thread_id: ThreadId, text: String) {
        self.request_result(Request::SetDraft { thread_id, text }, |_, _| {});
    }

    /// Take the message `queued` of the thread `id` out of its queue.
    pub fn dequeue(&self, id: ThreadId, queued: u64) {
        self.request(Request::Dequeue { thread_id: id, id: queued });
    }

    /// Send the message `queued` of the thread `id` now, before those queued ahead of it.
    pub fn send_queued(&self, id: ThreadId, queued: u64) {
        self.request(Request::SendQueued { thread_id: id, id: queued });
    }

    /// Whether the thread `id`, stopped by its agent's usage limit, goes on by itself when
    /// the limit resets.
    pub fn resume_at_reset(&self, id: ThreadId, on: bool) {
        self.request(Request::ResumeAtReset { thread_id: id, on });
    }

    pub fn respond(&self, thread_id: ThreadId, request_id: RequestId, decision: DecisionKind, reply: Option<RequestReply>) {
        self.request(Request::RespondRequest { thread_id, request_id, decision, reply });
    }

    /// Stop the turn of the thread `id` that runs.
    pub fn interrupt(&self, id: ThreadId) {
        let running = self.conversation(&id).and_then(|conversation| conversation.model.as_ref()?.running_turn()).map(|turn| turn.id.clone());
        self.request_result(Request::Interrupt { thread_id: id.clone(), send_held: true }, move |store, result| {
            let Err(error) = result else {
                return;
            };
            match running {
                Some(turn) if error.code == ErrorCode::Conflict && error.message == "no running turn" => store.turn_is_absent(&id, turn),
                _ => store.fail(error.message),
            }
        });
    }

    /// The host runs no turn of `id`, although `turn` is recorded as running.
    fn turn_is_absent(&mut self, id: &ThreadId, turn: TurnId) {
        let Some(conversation) = self.conversations.get_mut(id) else {
            return;
        };
        let still_shown = conversation.model.as_ref().and_then(|model| model.running_turn()).is_some_and(|running| running.id == turn);
        if !still_shown {
            return;
        }
        conversation.absent_turn = Some(turn);
        conversation.change(true, |_| true);
        if let Some(thread) = self.workspace.threads.iter_mut().find(|thread| thread.id == *id && thread.status == ThreadStatus::Running) {
            thread.status = ThreadStatus::Idle;
        }
        self.read_again(id);
    }

    /// Have the conversation of `id` come whole again, with what this chat missed of it.
    fn read_again(&mut self, id: &ThreadId) {
        let Some(client) = &self.client else {
            return;
        };
        let watched = self.subs.iter().find(|(_, thread)| *thread == id).map(|(sub, _)| *sub);
        if let Some(sub) = watched {
            self.subs.remove(&sub);
            client.unsubscribe(sub);
        }
        self.outbox().conversation_asked(id);
        self.subs.insert(client.subscribe(Topic::Thread(id.clone())), id.clone());
    }

    pub fn stop_subagent(&self, thread_id: ThreadId, item_id: ItemId) {
        self.request(Request::StopSubagent { thread_id, item_id });
    }

    pub fn stop_background_task(&self, thread_id: ThreadId, task_id: String) {
        self.request(Request::StopBackgroundTask { thread_id, task_id });
    }

    /// Ask again what the turn `turn_id`, which failed, was asked.
    pub fn retry_turn(&self, thread_id: ThreadId, turn_id: TurnId) {
        self.request(Request::RetryTurn { thread_id, turn_id });
    }

    /// Put the files back as they were before the turn `turn_id`.
    pub fn revert_turn(&self, thread_id: ThreadId, turn_id: TurnId) {
        self.request_result(Request::RevertTurn { thread_id, turn_id }, |store, result| match result {
            Ok(Response::Text { text }) => store.say(text),
            Ok(_) => store.say("Files restored"),
            Err(error) => store.fail(error.message),
        });
    }

    /// Call the thread `thread_id` `title`; the user is told when that fails.
    pub fn rename_thread(&mut self, thread_id: ThreadId, title: String) {
        self.starts_renaming(&thread_id, &title);
        self.request_result(Request::RenameThread { thread_id: thread_id.clone(), title }, move |store, result| {
            store.answered_rename(&thread_id, result.is_ok());
            if let Err(error) = result {
                store.fail(error.message);
            }
        });
    }

    /// The program showing the chat asks for thread `id` to be called `title`
    /// ([`Self::renaming`]), which it is here from now on. The program says how that ended
    /// with [`Self::answered_rename`].
    pub fn starts_renaming(&mut self, id: &ThreadId, title: &str) {
        self.renames.start(&mut self.workspace.threads, id, title);
    }

    /// Ask the host to call thread `thread_id` `title`; the future says why it did not.
    pub fn renaming(&self, thread_id: ThreadId, title: String) -> impl Future<Output = Result<(), String>> + Send + use<> {
        let answer = self.answer_to(Request::RenameThread { thread_id, title });
        async move { answer.await.map(drop).map_err(|error| error.message) }
    }

    /// The rename of thread `id` is over: the host took the title, or it has the one before.
    pub fn answered_rename(&mut self, id: &ThreadId, taken: bool) {
        self.renames.answered(&mut self.workspace.threads, id, taken);
    }

    /// Go on in a new thread for `harness` that knows this one's conversation, up to the
    /// end of `at_turn` when given.
    pub fn fork_thread(&self, thread_id: ThreadId, harness: HarnessId, at_turn: Option<TurnId>) {
        let body = Request::ForkThread { thread_id, harness: Some(harness), share_workspace: false, at_turn };
        self.request_result(body, |store, result| match result {
            Ok(Response::Forked { thread, .. }) => store.select_thread(thread.id),
            Ok(_) => {}
            Err(error) => store.fail(error.message),
        });
    }

    /// Show the thread the side questions about `id` are asked in, and ask it `question`
    /// when it holds one.
    pub fn ask_aside(&self, id: ThreadId, question: Outgoing) {
        self.request_result(Request::OpenAside { thread_id: id.clone() }, move |store, result| match result {
            Ok(Response::Thread { thread }) => {
                store.select_thread(thread.id.clone());
                if !question.is_empty() {
                    // Its workspace may still be opening: it works where the thread it is about does.
                    store.write_anyway(thread.id, question, loft_protocol::Delivery::Queue);
                }
            }
            Ok(_) => {}
            Err(error) => {
                store.fail(error.message);
                let typed = Outgoing { text: asides::typed(&question.text), ..question };
                store.give_back(id, typed);
            }
        });
    }

    pub fn reconnect_agent(&self, thread_id: ThreadId) {
        self.request_result(Request::ReconnectAgent { thread_id }, |store, result| match result {
            Ok(_) => store.say("The agent will reconnect on your next message."),
            Err(error) => store.fail(error.message),
        });
    }

    /// Find the files where the thread `id` works that match `query`, for [`Self::files`].
    pub fn look_for_files(&mut self, id: ThreadId, query: String) {
        if std::mem::replace(&mut self.looked_for, query.clone()) == query {
            return;
        }
        let body = Request::FindFiles { root: FsRoot::Thread(id), query: query.clone(), limit: 8 };
        self.request_result(body, move |store, result| {
            if let Ok(Response::Paths { paths }) = result
                && store.looked_for == query
            {
                store.files = paths;
            }
        });
    }

    /// The files found last.
    pub fn files(&self) -> &[String] {
        &self.files
    }
}
