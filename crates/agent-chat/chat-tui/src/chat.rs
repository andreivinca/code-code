//! The chat as it shows: the thread's name and settings around its conversation, what its
//! agent asks and the composer, and what the keys and the pointer do in them.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use agent_chat_model::active::{ActiveDot, DotState, LeadOf, shown_dots};
use agent_chat_model::artifacts::work_items;
use agent_chat_model::commands::{Command, command_in, offered};
use agent_chat_model::names::{harness_name, mode_label};
use agent_chat_model::recall;
use agent_chat_model::threads::row_title;
use code_code_tui_kit::{Hits, text, theme};
use loft_client::model::ThreadModel;
use loft_protocol::{Attachment, ItemBody, MessageId, Thread, ThreadId, ThreadWorkspace};
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};

use crate::Painter;
use crate::action::{Action, PopupOf};
use crate::ask::{Ask, Reply};
use crate::composer::{Composer, Typed};
use crate::place;
use crate::popup::{NO_THREADS, Popup, dot, lead_mark};
use crate::store::{ConnState, Delivery, News, Outgoing, Store, StoreEvent};
use crate::transcript::Transcript;
use crate::usage;
use crate::work::Work;

/// How long after the last key the draft is saved.
const SAVE_DRAFT_AFTER: Duration = Duration::from_millis(800);
/// How often what shows how long it takes is drawn.
const TICK: Duration = Duration::from_secs(1);
/// The rows under the conversation of a closed thread, in place of the composer.
const CLOSED_ROWS: u16 = 3;

/// What has the keyboard in the chat, when no list is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    Composer,
    Ask,
}

/// What the pointer drags since it was pressed.
enum Drag {
    /// Over the conversation; this is what the click does when nothing gets selected.
    Transcript(Option<Action>),
    Composer,
}

pub struct Chat {
    pub store: Store,
    transcript: Transcript,
    composer: Composer,
    ask: Option<Ask>,
    popup: Option<Popup>,
    focus: Focus,
    /// The thread the composer writes to.
    shown: Option<ThreadId>,
    /// What was typed in the threads shown before.
    drafts: HashMap<ThreadId, Outgoing>,
    /// When the text last changed, until it is saved.
    edited: Option<Instant>,
    hits: Hits<Action>,
    drag: Option<Drag>,
    /// The program that shows the chat has the dots of its threads elsewhere.
    switch_elsewhere: bool,
    /// The Lead whose chat it is, when it is one's.
    lead: LeadOf,
}

impl Chat {
    pub fn new(store: Store) -> Self {
        Self {
            store,
            transcript: Transcript::default(),
            composer: Composer::default(),
            ask: None,
            popup: None,
            focus: Focus::Composer,
            shown: None,
            drafts: HashMap::new(),
            edited: None,
            hits: Hits::default(),
            drag: None,
            switch_elsewhere: false,
            lead: LeadOf::Machine,
        }
    }

    /// Draw the Lead whose chat it is as the one `of` such a machine from now on.
    pub fn set_lead(&mut self, of: LeadOf) {
        self.lead = of;
    }

    /// Leave the dots of the threads, and the button that starts one, to the program that
    /// shows the chat.
    pub fn move_switch_elsewhere(&mut self) {
        self.switch_elsewhere = true;
    }

    /// Take what the chat's connection brought.
    pub fn take(&mut self, news: News) {
        self.store.take(news);
        self.settle();
    }

    /// What the chat asks whoever shows it to do, since the last time.
    pub fn take_events(&mut self) -> Vec<StoreEvent> {
        let (unsent, events): (Vec<_>, Vec<_>) = self.store.take_events().into_iter().partition(|event| matches!(event, StoreEvent::Unsent(_)));
        for event in unsent {
            if let StoreEvent::Unsent(id) = event {
                self.give_back(&id);
            }
        }
        events
    }

    /// Put the messages to `id` that could not be sent where they were typed.
    fn give_back(&mut self, id: &ThreadId) {
        for message in self.store.take_unsent(id) {
            match self.shown.as_ref() == Some(id) {
                true => self.composer.give_back(message),
                false => drop(self.drafts.insert(id.clone(), message)),
            }
        }
    }

    /// When the chat is to be drawn again although nothing happens.
    pub fn wake_after(&self) -> Option<Duration> {
        let counts = self.store.shown_model().is_some_and(|model| model.running_turn().is_some() || model.thread.limit.is_some());
        let saves = self.edited.map(|edited| SAVE_DRAFT_AFTER.saturating_sub(edited.elapsed()));
        [counts.then_some(TICK), saves].into_iter().flatten().min()
    }

    /// Follow what the store shows now: the thread, and what its agent asks.
    fn settle(&mut self) {
        self.store.follow_outbox();
        if self.store.selected() != self.shown.as_ref() {
            self.follow_thread();
        }
        let asked = self.store.shown_model().filter(|_| !self.is_closed()).and_then(|model| model.open_requests().next());
        if asked.map(|request| &request.id) != self.ask.as_ref().map(|ask| &ask.request.id) {
            self.ask = asked.cloned().map(Ask::new);
            // Keys meant for a message being typed must not answer what just came.
            self.focus = match self.ask.is_some() && self.composer.is_empty() {
                true => Focus::Ask,
                false => Focus::Composer,
            };
        }
        if self.edited.is_some_and(|edited| edited.elapsed() >= SAVE_DRAFT_AFTER) {
            self.save_draft();
        }
    }

    /// Whether the thread shown is closed: there is only its conversation to read, till the
    /// user opens it again.
    fn is_closed(&self) -> bool {
        self.shown.as_ref().is_some_and(|id| self.store.is_closed(id))
    }

    fn follow_thread(&mut self) {
        self.save_draft();
        let left = std::mem::replace(&mut self.shown, self.store.selected().cloned());
        let typed = self.composer.take();
        if let Some(left) = left.filter(|_| typed != Outgoing::default()) {
            self.drafts.insert(left, typed);
        }
        if let Some(id) = &self.shown {
            let saved = || Outgoing { text: self.store.saved_draft(id).unwrap_or_default().to_string(), files: Vec::new() };
            let draft = self.drafts.remove(id).unwrap_or_else(saved);
            self.composer.set(draft);
        }
        self.popup = None;
    }

    fn save_draft(&mut self) {
        if let (Some(_), Some(id)) = (self.edited.take(), &self.shown) {
            self.store.set_draft(id.clone(), self.composer.text());
        }
    }

    /// Where to click for each thing drawn that a click does something with.
    pub fn places(&self) -> Vec<Position> {
        self.hits.places(|action| *action != Action::Nothing)
    }

    /// Whether a list is open over the conversation, which Escape closes.
    pub fn has_popup(&self) -> bool {
        self.popup.is_some()
    }

    // Keys.

    /// Do what `key` does; `false` when it does nothing in the chat.
    pub fn key(&mut self, key: KeyEvent) -> bool {
        let taken = self.take_key(key);
        self.settle();
        taken
    }

    fn take_key(&mut self, key: KeyEvent) -> bool {
        if let Some(popup) = &mut self.popup {
            if let Some(action) = popup.key(key, &self.store) {
                self.perform(action);
            }
            return true;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::PageUp => self.transcript.scroll_page(-1),
            KeyCode::PageDown => self.transcript.scroll_page(1),
            KeyCode::Home if ctrl => self.transcript.scroll_to(0),
            KeyCode::End if ctrl => self.transcript.follow_end(),
            KeyCode::Char('t') if ctrl => self.perform(Action::Open(PopupOf::Threads)),
            KeyCode::BackTab => self.perform(Action::Open(PopupOf::Mode)),
            _ if self.is_closed() => return self.key_of_closed(key),
            _ if self.focus == Focus::Ask => self.key_of_ask(key),
            _ => return self.key_of_composer(key),
        }
        true
    }

    fn key_of_closed(&mut self, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Enter => self.perform(Action::Reopen),
            KeyCode::Tab => return false,
            _ => return self.key_beside_composer(key),
        }
        true
    }

    fn key_of_ask(&mut self, key: KeyEvent) {
        if key.code == KeyCode::Tab {
            self.focus = Focus::Composer;
            return;
        }
        let reply = self.ask.as_mut().and_then(|ask| ask.key(key));
        self.reply(reply);
    }

    fn key_of_composer(&mut self, key: KeyEvent) -> bool {
        let before = self.composer.text();
        let model = self.store.shown_model();
        match self.composer.key(key, || model.map(prompts).unwrap_or_default()) {
            Typed::Send(delivery) => self.send(delivery),
            Typed::Copy(text) => self.store.ask(StoreEvent::Copy(text)),
            Typed::Taken => {}
            Typed::Passed => return self.key_beside_composer(key),
        }
        if self.composer.text() != before {
            self.edited = Some(Instant::now());
        }
        true
    }

    fn key_beside_composer(&mut self, key: KeyEvent) -> bool {
        let copies = key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::CONTROL;
        match key.code {
            _ if copies && let Some(text) = self.transcript.selected_text() => self.store.ask(StoreEvent::Copy(text)),
            KeyCode::Esc if self.transcript.selected_text().is_some() => self.transcript.clear_selection(),
            KeyCode::Esc => self.perform(Action::Stop),
            _ if copies => self.perform(Action::Stop),
            KeyCode::Tab if self.ask.is_some() => self.focus = Focus::Ask,
            KeyCode::Tab => self.take_suggestion(),
            _ => return false,
        }
        true
    }

    /// Put in the empty composer what the agent guesses the user says next.
    fn take_suggestion(&mut self) {
        let suggestion = self.store.shown_model().and_then(|model| model.thread.suggestion.clone());
        if let Some(text) = suggestion.filter(|_| self.composer.is_empty()) {
            self.composer.set(Outgoing { text, files: Vec::new() });
        }
    }

    pub fn paste(&mut self, pasted: &str) {
        if let Some(popup) = &mut self.popup {
            return popup.paste(pasted);
        }
        if self.is_closed() {
            return;
        }
        if self.focus == Focus::Ask
            && let Some(ask) = &mut self.ask
        {
            return ask.paste(pasted);
        }
        match self.composer.paste(pasted) {
            Ok(()) => self.edited = Some(Instant::now()),
            Err(why) => self.store.fail(why),
        }
    }

    // What clicks and keys do.

    pub fn perform(&mut self, action: Action) {
        // What was chosen from a list closes it, except closing threads one after another.
        let stays = matches!(action, Action::Nothing | Action::StopTask(_) | Action::CloseThread(_) | Action::CloseIdle | Action::ShowThreadMenu(..) | Action::LoadMore);
        if !stays {
            self.popup = None;
        }
        match action {
            Action::Nothing | Action::Dismiss => {}
            Action::Toggle(key, default) => drop(self.transcript.toggle(&key, default)),
            Action::ToggleAgent(id) => {
                if self.transcript.toggle(&id.0, false) {
                    self.store.load_steps(&id);
                }
            }
            Action::ShowAgent(id) => {
                let agent = self.store.shown_model().and_then(|model| work_items(model).into_iter().find(|item| item.id == id));
                if let Some(agent) = agent {
                    self.transcript.show_agent(agent);
                }
            }
            Action::ScrollTo(row) => self.transcript.scroll_to(row),
            Action::ToEnd => self.transcript.follow_end(),
            Action::Copy(text) => self.store.ask(StoreEvent::Copy(text)),
            Action::Open(of) => self.open(of),
            Action::LoadMore => {
                if let Some(popup) = &mut self.popup {
                    popup.load_more();
                }
            }
            Action::SelectThread(id) => self.store.select_thread(id),
            Action::OpenThread(id) => self.store.open_thread(id),
            Action::Reopen => {
                self.store.reopen();
                self.focus = Focus::Composer;
            }
            Action::CloseThread(id) => self.store.ask(StoreEvent::CloseThread(id)),
            Action::CloseIdle => self.store.close_idle(),
            Action::ShowThreadMenu(id, at) => self.store.ask(StoreEvent::ShowThreadMenu(id, at)),
            Action::NewThread => self.store.new_thread(),
            Action::Send => self.send(Delivery::Queued),
            Action::Detach(ix) => self.composer.detach(ix),
            Action::Complete(ix) => {
                self.composer.complete(ix);
                self.edited = Some(Instant::now());
            }
            Action::Decide(decision) => {
                let reply = self.ask.as_mut().and_then(|ask| ask.decide(decision));
                self.reply(reply);
            }
            Action::PickOption(ix) => {
                self.focus = Focus::Ask;
                let reply = self.ask.as_mut().and_then(|ask| ask.choose(ix));
                self.reply(reply);
            }
            Action::TypeAnswer => {
                self.focus = Focus::Ask;
                if let Some(ask) = &mut self.ask {
                    ask.type_answer();
                }
            }
            Action::ShowQuestion(ix) => {
                if let Some(ask) = &mut self.ask {
                    ask.show_question(ix);
                }
            }
            Action::Compose => self.focus = Focus::Composer,
            Action::Reconnect => self.store.retry_now(),
            action => {
                if let Some(id) = self.shown.clone() {
                    self.perform_in(id, action);
                }
            }
        }
    }

    /// Do `action`, which is about the thread `id`.
    fn perform_in(&mut self, id: ThreadId, action: Action) {
        match action {
            Action::OpenFile(path) => self.store.ask(StoreEvent::OpenFile { thread: id, path }),
            Action::OpenArtifact(title) => self.store.ask(StoreEvent::OpenArtifact { thread: id, title }),
            Action::ShowChanges => self.store.ask(StoreEvent::ShowChanges(id)),
            Action::Pick(pick) => self.store.pick(id, pick),
            Action::PickModelOf(agent, model) => self.store.pick_model_of(id, agent, model),
            Action::WorkIn(place) => self.store.set_thread_workspace(id, place),
            Action::SetBranch(branch) => self.store.set_thread_branch(id, branch),
            Action::ConfirmWorkspace(revision) => self.store.confirm_workspace(id, revision),
            Action::Fork(agent, turn) => self.store.fork_thread(id, agent, turn),
            Action::Retry(turn) => self.store.retry_turn(id, turn),
            Action::Revert(turn) => self.store.revert_turn(id, turn),
            Action::StopAgent(item) => self.store.stop_subagent(id, item),
            Action::StopTask(task) => self.store.stop_background_task(id, task),
            Action::SendQueued(queued) => self.store.send_queued(id, queued),
            Action::Dequeue(queued) => self.store.dequeue(id, queued),
            Action::EditQueued(queued) => self.edit_queued(id, queued),
            Action::SendAgain(message) => self.store.send_again(&message),
            Action::EditUnsent(message) => self.edit_unsent(&message),
            Action::DropUnsent(message) => self.store.drop_unsent(&message),
            Action::ResumeAtReset(on) => self.store.resume_at_reset(id, on),
            Action::Stop if self.store.is_running(&id) => self.store.interrupt(id),
            Action::ReconnectAgent => self.store.reconnect_agent(id),
            Action::ResetLimits(reset) => self.store.reset_limits(&id, reset),
            _ => {}
        }
    }

    fn open(&mut self, of: PopupOf) {
        if let (PopupOf::Place, Some(id)) = (&of, &self.shown) {
            self.store.list_places(id.clone());
        }
        if of == PopupOf::Model {
            for agent in self.store.agents() {
                self.store.ensure_models(agent);
            }
        }
        if of == PopupOf::Usage
            && let Some(harness) = self.shown.as_ref().and_then(|id| self.store.thread(id)).map(|thread| thread.harness.clone())
        {
            self.store.load_limits(harness);
        }
        self.popup = Some(Popup::new(of));
    }

    /// Take the message out of the queue and into the composer.
    fn edit_queued(&mut self, id: ThreadId, queued: u64) {
        let message = self.store.shown_model().and_then(|model| model.queue.iter().find(|message| message.id == queued)).cloned();
        let Some(message) = message else {
            return;
        };
        if !message.attachments.is_empty() {
            return self.store.fail("A queued message with files can be sent or removed, not edited.");
        }
        self.composer.give_back(Outgoing { text: message.text, files: Vec::new() });
        self.focus = Focus::Composer;
        self.store.dequeue(id, queued);
    }

    /// Take the message `id`, which was not sent, back into the composer.
    fn edit_unsent(&mut self, id: &MessageId) {
        if let Some(message) = self.store.take_to_edit(id) {
            self.composer.give_back(message);
            self.focus = Focus::Composer;
        }
    }

    fn reply(&mut self, reply: Option<Reply>) {
        let (Some(Reply { decision, reply }), Some(ask)) = (reply, &self.ask) else {
            return;
        };
        let request = &ask.request;
        self.store.respond(request.thread_id.clone(), request.id.clone(), decision, reply);
        self.focus = Focus::Composer;
    }

    fn send(&mut self, delivery: Delivery) {
        if self.composer.is_empty() {
            return;
        }
        let Some(id) = self.shown.clone() else {
            return self.store.fail("There is no thread to send this to yet.");
        };
        if let Some(command) = command_in(&self.composer.text()) {
            let files = self.composer.take().files;
            return self.run(command, id, files);
        }
        self.edited = None;
        self.transcript.follow_end();
        let message = self.composer.take();
        self.store.send(id, message, delivery);
    }

    /// Do `command`, typed in the thread `id` with `files` attached, which only a side
    /// question takes along.
    fn run(&mut self, command: Command, id: ThreadId, files: Vec<Attachment>) {
        let action = match command {
            Command::Aside(text) => return self.store.ask_aside(id, Outgoing { text, files }),
            Command::Rename(title) => {
                self.composer.give_back(Outgoing { text: String::new(), files });
                return self.store.rename_thread(id, title);
            }
            Command::NewThread => Action::NewThread,
            Command::Threads => Action::Open(PopupOf::Threads),
            Command::Model => Action::Open(PopupOf::Model),
            Command::Effort => Action::Open(PopupOf::Effort),
            Command::Mode => Action::Open(PopupOf::Mode),
            Command::Usage => Action::Open(PopupOf::Usage),
            Command::Changes => Action::ShowChanges,
            Command::Artifacts => Action::Open(PopupOf::Artifacts),
            Command::Reconnect => Action::ReconnectAgent,
        };
        self.composer.give_back(Outgoing { text: String::new(), files });
        self.perform(action);
    }

    // The pointer.

    /// Do what the mouse does; `clicks` counts the presses at the same place.
    pub fn mouse(&mut self, mouse: MouseEvent, clicks: u8) {
        let position = Position { x: mouse.column, y: mouse.row };
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => self.press(position, clicks),
            MouseEventKind::Drag(MouseButton::Left) => match &self.drag {
                Some(Drag::Transcript(_)) => self.transcript.drag(position),
                Some(Drag::Composer) => self.composer.point(position, true),
                None => {}
            },
            MouseEventKind::Up(MouseButton::Left) => self.release(),
            _ => {}
        }
        self.settle();
    }

    /// Press the right button at `position`; whether what is there has a menu, which opens.
    pub fn press_right(&mut self, position: Position) -> bool {
        let menu = self.hits.menu(position);
        let has_menu = menu.is_some();
        self.perform(menu.unwrap_or(Action::Nothing));
        has_menu
    }

    fn press(&mut self, position: Position, clicks: u8) {
        self.drag = None;
        let target = self.hits.target(position).map(|(action, _)| action);
        if let Some(popup) = &self.popup {
            return match popup.area.contains(position) {
                true => self.perform(target.unwrap_or(Action::Nothing)),
                false => self.popup = None,
            };
        }
        self.transcript.clear_selection();
        if self.composer.is_completing() && matches!(target, Some(Action::Complete(_))) {
            self.perform(target.unwrap_or(Action::Nothing));
        } else if self.transcript.holds(position) {
            self.transcript.press(position, clicks == 2);
            self.drag = Some(Drag::Transcript(target));
        } else if !self.is_closed() && self.composer.press(position, clicks) {
            self.focus = Focus::Composer;
            self.drag = Some(Drag::Composer);
        } else if let Some(action) = target {
            self.perform(action);
        }
    }

    fn release(&mut self) {
        let Some(Drag::Transcript(action)) = self.drag.take() else {
            return;
        };
        match (self.transcript.selected_text(), action) {
            (Some(text), _) => self.store.ask(StoreEvent::Copy(text)),
            (None, Some(action)) => self.perform(action),
            (None, None) => {}
        }
    }

    /// Scroll by `rows`, down when positive.
    pub fn wheel(&mut self, rows: isize) {
        match &mut self.popup {
            Some(popup) => popup.scroll(rows),
            None => self.transcript.scroll(rows),
        }
    }

    // Drawing.

    /// Draw the chat in `area`, with the pointer at `pointer`; where the caret goes, if it
    /// shows.
    pub fn draw(&mut self, buffer: &mut Buffer, area: Rect, pointer: Position, has_keyboard: bool) -> Option<Position> {
        self.store.fill_when_empty();
        self.settle();
        let mut hits = std::mem::take(&mut self.hits);
        hits.clear();
        let mut painter = Painter { buffer, hits: &mut hits, pointer, caret: None };
        painter.fill(area, theme::CHAT);
        if area.height > 4 && area.width > 12 {
            self.draw_parts(&mut painter, area, has_keyboard);
        }
        let caret = painter.caret;
        self.hits = hits;
        caret
    }

    fn draw_parts(&mut self, painter: &mut Painter, area: Rect, has_keyboard: bool) {
        self.draw_header(painter, Rect { height: 1, ..area }, has_keyboard);
        let mut body = Rect { y: area.y + 1, height: area.height - 1, ..area };
        if let ConnState::Disconnected(why) = &self.store.conn {
            let line = Rect { y: body.bottom() - 1, height: 1, ..body };
            let right = painter.button_before(line.right(), line.y, " Retry ", theme::ACCENT, Action::Reconnect);
            painter.text(line.x + 1, line.y, right.saturating_sub(line.x + 2), why, theme::WARNING);
            body.height -= 1;
        }
        let thread = self.shown.as_ref().and_then(|id| self.store.thread(id)).cloned();
        match thread {
            Some(thread) => self.draw_thread(painter, body, &thread, has_keyboard),
            None => self.draw_no_thread(painter, body),
        }
        if let Some(popup) = &mut self.popup {
            let over = Rect { x: body.x + 1, width: body.width - 2, ..body };
            popup.draw(painter, over, &self.store, has_keyboard);
        }
    }

    /// Draw the threads' dots and what makes a new one, the name of the one shown, where it
    /// works and what its work left.
    fn draw_header(&self, painter: &mut Painter, line: Rect, has_keyboard: bool) {
        painter.fill(line, theme::SIDEBAR);
        let thread = self.shown.as_ref().and_then(|id| self.store.thread(id));
        let mut right = line.right();
        let listed = Work::shown(&self.store).len();
        if listed > 0 {
            right = painter.button_before(right, line.y, &format!(" ▤ {listed} ▾ "), theme::ACCENT, Action::Open(PopupOf::Artifacts));
        }
        if let Some((thread, label)) = thread.and_then(|thread| Some((thread, place::label(thread, self.store.git.branch.as_deref())?))) {
            let has_menu = place::has_menu(thread);
            let label = place::fitted(&label, line.width / 3, has_menu);
            right = match has_menu {
                true => painter.button_before(right, line.y, &label, theme::FOREGROUND, Action::Open(PopupOf::Place)),
                false => painter.text_before(right, line.y, &label, theme::MUTED),
            };
        }
        let mut x = line.x + 1;
        if self.store.is_leads() {
            let (mark, color) = lead_mark(self.lead);
            x += painter.text(x, line.y, 1, mark, color) + 1;
        }
        if !self.switch_elsewhere {
            x += self.draw_switch(painter, x, line.y) + 1;
        }
        let title = match thread {
            Some(thread) => row_title(thread),
            None if self.store.is_leads() => "Lead",
            None => "Chat",
        };
        let color = match has_keyboard {
            true => theme::BRIGHT,
            false => theme::FOREGROUND,
        };
        painter.text(x, line.y, right.saturating_sub(x + 1), title, Style::new().fg(color).add_modifier(Modifier::BOLD));
    }

    /// Draw a dot for each active thread, in a button that lists them all, and the button
    /// that starts one; the columns they took.
    fn draw_switch(&self, painter: &mut Painter, x: u16, y: u16) -> u16 {
        let shown = self.store.selected();
        let states: Vec<DotState> = self.store.active_threads().iter().map(|(entry, thread)| ActiveDot::of(entry, thread, shown).state).collect();
        let dots = shown_dots(&states);
        let more = match (states.len(), states.len() - dots.len()) {
            (0, _) => format!("{NO_THREADS} "),
            (_, 0) => String::new(),
            (_, more) => format!("+{more} "),
        };
        let columns = (1 + dots.len() * 2 + text::width(&more)) as u16;
        let button = Style::new().fg(theme::FOREGROUND).bg(theme::ACTIVE);
        painter.button(x, y, &" ".repeat(columns.into()), button, Action::Open(PopupOf::Threads));
        let background = painter.buffer[(x, y)].bg;
        let mut at = x + 1;
        for ix in dots {
            let (mark, color) = dot(states[ix]);
            at += painter.text(at, y, 2, &format!("{mark} "), Style::new().fg(color).bg(background));
        }
        painter.text(at, y, x + columns - at, &more, button.bg(background));
        columns + 1 + painter.button(x + columns + 1, y, " + ", button, Action::NewThread)
    }

    /// Say why no thread shows, and what to do.
    fn draw_no_thread(&self, painter: &mut Painter, body: Rect) {
        let (says, action) = match &self.store.conn {
            ConnState::Connecting => ("Connecting…", None),
            ConnState::Disconnected(_) => ("Not connected", Some((" Retry ", Action::Reconnect))),
            ConnState::Connected if self.store.is_starting() => ("Starting a thread…", None),
            ConnState::Connected if !self.store.knows_threads() => ("Reading the threads…", None),
            ConnState::Connected => ("No thread shows", Some((" New thread ", Action::NewThread))),
        };
        let y = body.y + body.height / 3;
        centered(painter, body, y, says, Style::new().fg(theme::MUTED));
        if let Some((label, action)) = action {
            let x = body.x + body.width.saturating_sub(text::width(label) as u16) / 2;
            painter.button(x, y + 2, label, Style::new().fg(theme::BRIGHT).bg(theme::STATUS), action);
        }
    }

    fn draw_thread(&mut self, painter: &mut Painter, body: Rect, thread: &Thread, has_keyboard: bool) {
        if self.is_closed() {
            return self.draw_closed(painter, body, thread);
        }
        let has_keyboard = has_keyboard && self.popup.is_none();
        let composer = (self.composer.height(body.width.saturating_sub(6)) + 3).min(body.height);
        let composer = Rect { x: body.x + 1, y: body.bottom() - composer, width: body.width - 2, height: composer };
        let mut above = Rect { height: composer.y - body.y, ..body };
        if let Some(ask) = &mut self.ask {
            let height = ask.height(&thread.harness, &thread.cwd, composer.width).min(above.height);
            let area = Rect { y: composer.y - height, height, ..composer };
            ask.draw(painter, area, &thread.harness, &thread.cwd, has_keyboard && self.focus == Focus::Ask);
            above.height -= height;
        }
        self.draw_conversation(painter, above, thread);
        self.draw_composer(painter, composer, thread, has_keyboard && self.focus == Focus::Composer);
        self.offer_completions(thread);
        let over = Rect { x: composer.x + 1, width: composer.width - 2, ..body };
        self.composer.draw_completions(painter, over, composer.y);
    }

    /// Draw the conversation of the closed `thread`, over what opens it again.
    fn draw_closed(&mut self, painter: &mut Painter, body: Rect, thread: &Thread) {
        let bar = Rect { y: body.bottom() - CLOSED_ROWS.min(body.height), height: CLOSED_ROWS.min(body.height), ..body };
        self.draw_conversation(painter, Rect { height: bar.y - body.y, ..body }, thread);
        painter.fill(bar, theme::INPUT);
        let line = Rect { y: bar.y + bar.height / 2, height: 1, ..bar };
        let right = painter.button_before(line.right() - 1, line.y, " Reopen (Enter) ", Style::new().fg(theme::BRIGHT).bg(theme::STATUS), Action::Reopen);
        painter.text(line.x + 2, line.y, right.saturating_sub(line.x + 3), "This thread is closed", theme::MUTED);
    }

    fn draw_conversation(&mut self, painter: &mut Painter, area: Rect, thread: &Thread) {
        let conversation = self.store.conversation(&thread.id);
        let Some((model, revision)) = conversation.and_then(|conversation| Some((conversation.model.as_ref()?, conversation.revision))) else {
            return centered(painter, area, area.y + area.height / 3, "Reading the conversation…", Style::new().fg(theme::MUTED));
        };
        let (written, changes) = self.store.written(&thread.id);
        if model.items.is_empty() && model.queue.is_empty() && written.is_empty() {
            return self.draw_welcome(painter, area, thread);
        }
        let older = model.older;
        self.transcript.update(model, &written, revision + changes, &self.store.workspace.threads, area);
        if let Some(agent) = self.transcript.reach_wanted() {
            self.store.load_steps(&agent);
        }
        self.transcript.draw(painter);
        if older && self.transcript.wants_older() {
            self.store.load_older();
        }
    }

    fn draw_welcome(&self, painter: &mut Painter, area: Rect, thread: &Thread) {
        let y = area.y + area.height / 3;
        centered(painter, area, y, "What should we work on?", Style::new().fg(theme::BRIGHT).add_modifier(Modifier::BOLD));
        let machine = self.store.machine().map(|machine| format!(" on {machine}")).unwrap_or_default();
        let folder = match &thread.workspace {
            ThreadWorkspace::NewWorktree { .. } => "a new worktree".to_string(),
            _ => thread.cwd.clone(),
        };
        centered(painter, area, y + 2, &format!("{} works in {folder}{machine}", harness_name(&thread.harness)), Style::new().fg(theme::MUTED));
    }

    fn draw_composer(&mut self, painter: &mut Painter, area: Rect, thread: &Thread, has_keyboard: bool) {
        let background = match has_keyboard {
            true => theme::COMPOSER,
            false => theme::INPUT,
        };
        painter.fill(area, background);
        if area.height < 4 {
            return;
        }
        let running = self.store.is_running(&thread.id);
        let inside = Rect { x: area.x + 2, y: area.y + 1, width: area.width.saturating_sub(4), height: area.height - 3 };
        let placeholder = match (&thread.suggestion, running) {
            (_, true) => "Queue a message (Ctrl+Enter sends it now)".to_string(),
            (Some(suggestion), false) => format!("{suggestion}  (Tab)"),
            (None, false) => format!("Message {}   / commands   @ files", harness_name(&thread.harness)),
        };
        self.composer.draw(painter, inside, &placeholder, has_keyboard);
        let chips = Rect { y: area.bottom() - 2, height: 1, ..inside };
        self.draw_chips(painter, chips, thread, running, theme::lit(background));
    }

    /// Draw what the thread runs with, and what sends the message and stops the turn, on
    /// `raised`.
    fn draw_chips(&self, painter: &mut Painter, line: Rect, thread: &Thread, running: bool, raised: Color) {
        let mut right = line.right();
        if !running || !self.composer.is_empty() {
            let style = match self.composer.is_empty() {
                true => Style::new().fg(theme::MUTED).bg(raised),
                false => Style::new().fg(theme::BRIGHT).bg(theme::STATUS),
            };
            right = painter.button_before(right, line.y, " ↑ ", style, Action::Send) - 1;
        }
        if running {
            right = painter.button_before(right, line.y, " ■ Stop ", Style::new().fg(theme::ERROR).bg(raised), Action::Stop) - 1;
        }
        let has_efforts = self.store.model_of(thread).is_some_and(|model| !model.efforts.is_empty());
        let effort = has_efforts.then(|| (thread.effort.clone().unwrap_or_else(|| "Default effort".into()), PopupOf::Effort));
        let chips = [Some((self.store.model_label(thread), PopupOf::Model)), effort, Some((mode_label(thread.permission_mode).into(), PopupOf::Mode)), Some((usage::label(&self.store), PopupOf::Usage))];
        let mut x = line.x;
        for (label, of) in chips.into_iter().flatten() {
            let label = format!("{label} ▾");
            if x + text::width(&label) as u16 > right {
                return;
            }
            x += painter.button(x, line.y, &label, theme::MUTED, Action::Open(of)) + 2;
        }
    }

    fn offer_completions(&mut self, thread: &Thread) {
        if let Some(query) = self.composer.file_wanted() {
            self.store.look_for_files(thread.id.clone(), query.to_string());
        }
        let commands = match self.composer.is_typing_command() {
            true => offered(self.store.commands(thread)),
            false => Vec::new(),
        };
        self.composer.offer(&commands, self.store.files());
    }

    /// The most telling of how the chat's active threads stand, for whoever lists chats.
    pub fn telling_state(&self) -> Option<DotState> {
        let shown = self.store.selected();
        let states = self.store.active_threads();
        DotState::most_telling(states.iter().map(|(entry, thread)| ActiveDot::of(entry, thread, shown).state))
    }
}

/// The messages sent in the thread, the first one first.
fn prompts(model: &ThreadModel) -> Vec<String> {
    let said = model.not_loaded().map(|turn| &turn.message).chain(&model.items).filter(|item| item.parent_id.is_none());
    recall::history(said.filter_map(|item| match &item.body {
        ItemBody::UserMessage { text, .. } => Some(text.as_str()),
        _ => None,
    }))
}

fn centered(painter: &mut Painter, area: Rect, y: u16, says: &str, style: Style) {
    let says = text::fit(says, usize::from(area.width.saturating_sub(2)));
    let x = area.x + area.width.saturating_sub(text::width(&says) as u16) / 2;
    if y < area.bottom() {
        painter.text(x, y, area.width, &says, style);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::ShownGit;
    use crate::store::places::tests::list_branches;
    use crate::store::selection::tests::chat_showing;
    use crate::transcript::tests::{conversation, published, said, starting, subagent, wrote};

    /// The rows of `chat` as it draws them.
    fn drawn(chat: &mut Chat) -> Vec<String> {
        drawn_across(chat, 60)
    }

    fn drawn_across(chat: &mut Chat, columns: u16) -> Vec<String> {
        let area = Rect::new(0, 0, columns, 20);
        let mut buffer = Buffer::empty(area);
        chat.draw(&mut buffer, area, Position::new(99, 99), true);
        let row = |y: u16| (0..area.width).map(|x| buffer[(x, y)].symbol()).collect::<String>().trim_end().to_string();
        (0..area.height).map(row).collect()
    }

    fn click(chat: &mut Chat, x: u16, y: u16) {
        for kind in [MouseEventKind::Down(MouseButton::Left), MouseEventKind::Up(MouseButton::Left)] {
            chat.mouse(MouseEvent { kind, column: x, row: y, modifiers: KeyModifiers::NONE }, 1);
        }
    }

    #[test]
    fn the_header_lists_what_the_thread_published() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let items = vec![said("1", "go"), published("2", "Plan", 1), published("3", "Report", 1), published("4", "Plan", 2)];
        let mut chat = Chat::new(chat_showing(&runtime, conversation("completed", items)));
        let header = drawn(&mut chat).remove(0);
        let at = header.chars().position(|c| c == '▤').unwrap();
        assert!(header.contains("▤ 2 ▾"), "{header}");

        click(&mut chat, at as u16, 0);
        let rows = drawn(&mut chat);
        let row = |title: &str| rows.iter().position(|row| row.contains(&format!("▤ {title}"))).unwrap();
        assert!(rows[row("Plan")].contains("v2") && row("Plan") < row("Report"), "{rows:#?}");

        click(&mut chat, 8, row("Report") as u16);
        assert!(matches!(chat.take_events().as_slice(), [StoreEvent::OpenArtifact { title, .. }] if title == "Report"));
        assert!(!chat.has_popup());
    }

    #[test]
    fn the_list_has_the_changed_files_and_the_subagents_too() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let long = (0..40).map(|line| format!("line {line}")).collect::<Vec<_>>().join("\n\n");
        let items = vec![said("1", "go"), subagent("2", "Check the docs"), wrote("3", &long)];
        let mut chat = Chat::new(chat_showing(&runtime, conversation("completed", items)));
        chat.store.git.changed_files = 3;
        assert!(drawn(&mut chat)[0].contains("▤ 2 ▾"));

        chat.perform(Action::Open(PopupOf::Artifacts));
        let rows = drawn(&mut chat);
        let row = |title: &str| rows.iter().position(|row| row.contains(title)).unwrap();
        assert!(rows[row("Changed files")].contains('3') && row("Changed files") < row("Subagents"), "{rows:#?}");
        click(&mut chat, 8, row("Changed files") as u16);
        assert!(matches!(chat.take_events().as_slice(), [StoreEvent::ShowChanges(_)]));

        chat.perform(Action::Open(PopupOf::Artifacts));
        drawn(&mut chat);
        click(&mut chat, 8, row("Check the docs") as u16);
        let rows = drawn(&mut chat);
        assert!(rows.iter().any(|row| row.contains("◈ Check the docs")), "{rows:#?}");
    }

    #[test]
    fn the_list_has_the_images_of_the_replies_whose_path_a_click_copies() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let items = vec![said("1", "go ![mine](/tmp/mine.png)"), wrote("2", "Done: ![New header](/tmp/header.png)")];
        let mut chat = Chat::new(chat_showing(&runtime, conversation("completed", items)));
        assert!(drawn(&mut chat)[0].contains("▤ 1 ▾"));

        chat.perform(Action::Open(PopupOf::Artifacts));
        let rows = drawn(&mut chat);
        let row = rows.iter().position(|row| row.contains("▨ New header")).unwrap();
        click(&mut chat, 8, row as u16);
        assert!(matches!(chat.take_events().as_slice(), [StoreEvent::Copy(path)] if path == "/tmp/header.png"));
    }

    /// A chat whose thread started the thread `tests`, of the project at `/other` when it is
    /// `elsewhere`.
    fn chat_that_started(runtime: &tokio::runtime::Runtime, elsewhere: bool) -> Chat {
        let model = conversation("running", vec![said("1", "go"), starting("2", "tests")]);
        let mut tests = model.thread.clone();
        tests.id = ThreadId("tests".into());
        tests.title = "Write the tests".into();
        tests.status = loft_protocol::ThreadStatus::Running;
        tests.parent = serde_json::from_value(serde_json::json!({ "thread_id": "t", "kind": "spawned" })).unwrap();
        if elsewhere {
            tests.project_id = loft_protocol::ProjectId("other".into());
            tests.ide_binding = serde_json::from_value(serde_json::json!({ "project_path": "/other", "project_kind": "folder", "choice": "local", "provisioning": "reuse_original", "request_id": "asked" })).unwrap();
        }
        let mut store = chat_showing(runtime, model);
        store.workspace.threads.push(tests);
        Chat::new(store)
    }

    #[test]
    fn a_thread_the_agent_started_is_a_row_that_shows_it() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let mut chat = chat_that_started(&runtime, false);
        let rows = drawn(&mut chat);
        let row = rows.iter().position(|row| row.contains("◈ Write the tests")).unwrap_or_else(|| panic!("{rows:#?}"));
        assert!(rows[row + 1].contains("Working · Claude"), "{rows:#?}");
        click(&mut chat, 6, row as u16);
        assert_eq!(chat.store.selected(), Some(&ThreadId("tests".into())));
    }

    #[test]
    fn the_list_has_the_threads_the_agent_started_counted() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let mut chat = chat_that_started(&runtime, true);
        assert!(drawn(&mut chat)[0].contains("▤ 1 ▾"));
        chat.perform(Action::Open(PopupOf::Artifacts));
        let rows = drawn(&mut chat);
        let heading = rows.iter().position(|row| row.contains("Threads · 1")).unwrap_or_else(|| panic!("{rows:#?}"));
        click(&mut chat, 8, heading as u16 + 1);
        assert!(matches!(chat.take_events().as_slice(), [StoreEvent::OpenThread { project_path, .. }] if project_path == "/other"));
    }

    #[test]
    fn a_closed_thread_is_read_until_it_is_reopened() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let mut model = conversation("completed", vec![said("1", "go"), wrote("2", "All done")]);
        model.thread.started_at_ms = Some(1);
        model.thread.active_at_ms = Some(0);
        let mut chat = Chat::new(chat_showing(&runtime, model));
        let rows = drawn(&mut chat);
        assert!(rows.iter().any(|row| row.contains("All done")) && rows.iter().any(|row| row.contains("Reopen")), "{rows:#?}");
        assert!(!rows.iter().any(|row| row.contains("Message Claude")), "{rows:#?}");
        press(&mut chat, KeyCode::Char('x'));
        chat.paste("typed");
        press(&mut chat, KeyCode::Enter);
        let rows = drawn(&mut chat);
        assert!(rows.iter().any(|row| row.contains("Message Claude")) && !rows.iter().any(|row| row.contains("Reopen")), "{rows:#?}");
    }

    #[test]
    fn a_thread_whose_work_left_nothing_has_no_list_in_its_header() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let mut chat = Chat::new(chat_showing(&runtime, conversation("completed", vec![said("1", "go")])));
        assert!(!drawn(&mut chat)[0].contains('▤'));
    }

    /// The chip below the message opens the usage, where using an early reset is asked about.
    #[test]
    fn the_usage_tells_the_context_and_the_plan_s_limits() {
        use agent_chat_model::limits::PlanLimits;
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let mut model = conversation("completed", vec![said("1", "go")]);
        model.turns[0].context = Some(loft_protocol::ContextUse { tokens: 50_000, window: Some(200_000) });
        let harness = model.thread.harness.clone();
        let mut chat = Chat::new(chat_showing(&runtime, model));
        let limits = PlanLimits::read(&serde_json::json!({ "rateLimits": {
            "rateLimits": { "primary": { "usedPercent": 35, "windowDurationMins": 300 } },
            "rateLimitResetCredits": { "availableCount": 1 },
        } }));

        let rows = drawn(&mut chat);
        let (y, x) = rows.iter().enumerate().find_map(|(y, row)| Some((y, row.chars().position(|c| c == '◔')?))).expect("the chip");
        assert!(rows[y].contains("◔ 25% ▾"), "{rows:#?}");
        click(&mut chat, x as u16, y as u16);
        assert!(!drawn(&mut chat).iter().any(|row| row.contains("Plan usage")));
        chat.store.tell_limits(harness, limits);
        let rows = drawn(&mut chat);
        let row = |title: &str| rows.iter().position(|row| row.contains(title)).unwrap_or_else(|| panic!("no {title} in {rows:#?}"));
        assert!(rows[row("Context window")].contains("25%") && rows[row("Context window")].contains("50k of 200k"), "{rows:#?}");
        assert!(rows[row("5-hour limit")].contains("35%"));
        assert!(drawn_across(&mut chat, 44).iter().any(|row| row.contains("5-hour limit") && row.contains("35%")));
        drawn(&mut chat);

        click(&mut chat, 8, row("↻ Limit reset") as u16);
        assert!(drawn(&mut chat).iter().any(|row| row.contains("Reset the limits")));
    }

    /// A chat that shows a thread of a project on the branch `tui`, made with its commit
    /// pinned.
    fn chat_on_a_branch(runtime: &tokio::runtime::Runtime, change: impl FnOnce(&mut Thread)) -> Chat {
        let mut model = conversation("completed", vec![said("1", "go")]);
        model.thread.workspace_revision = 4;
        model.thread.checkout_origin = serde_json::from_value(serde_json::json!({
            "base_branch": "tui", "repo_root": "/src", "common_dir": "/src/.git", "base_oid": "abc", "worktree_name": "calm-river",
        }))
        .unwrap();
        change(&mut model.thread);
        let mut store = chat_showing(runtime, model);
        store.git = ShownGit { branch: Some("tui".into()), changed_files: 2 };
        list_branches(&mut store, &[("tui", Some("/src")), ("main", None), ("taken", Some("/worktrees/other"))]);
        Chat::new(store)
    }

    fn press(chat: &mut Chat, code: KeyCode) {
        chat.key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    #[test]
    fn the_header_has_the_branch_before_the_artifacts_and_a_title_that_does_nothing() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let mut chat = chat_on_a_branch(&runtime, |thread| thread.title = "Fix the build".into());
        chat.move_switch_elsewhere();
        let header = drawn(&mut chat).remove(0);
        assert!(header.starts_with(" Fix the build ") && header.ends_with("⎇ tui ▾  ▤ 1 ▾"), "{header}");
        click(&mut chat, 3, 0);
        assert!(!chat.has_popup());
        click(&mut chat, header.chars().position(|c| c == '⎇').unwrap() as u16, 0);
        assert!(drawn(&mut chat)[1].contains("Work in"));
    }

    #[test]
    fn a_started_thread_switches_to_a_branch_checked_out_nowhere() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let mut chat = chat_on_a_branch(&runtime, |thread| thread.started_at_ms = Some(1));
        chat.popup = Some(Popup::new(PopupOf::Place));
        // The checkout and the worktree can no longer be chosen.
        press(&mut chat, KeyCode::Up);
        chat.popup = Some(Popup::new(PopupOf::Branches));
        let rows = drawn(&mut chat);
        assert!(rows.iter().any(|row| row.contains("taken") && row.contains("in other")), "{rows:#?}");
        assert!(rows.iter().any(|row| row.contains("✓ tui")), "{rows:#?}");
        press(&mut chat, KeyCode::Down);
        press(&mut chat, KeyCode::Down);
        press(&mut chat, KeyCode::Enter);
        assert!(matches!(chat.take_events().as_slice(), [StoreEvent::SwitchBranch { revision: 4, branch, .. }] if branch == "main"));
    }

    #[test]
    fn a_thread_whose_worktree_was_removed_only_says_where_it_was() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let mut chat = chat_on_a_branch(&runtime, |thread| {
            thread.workspace = ThreadWorkspace::Released { path: "/worktrees/calm-river".into(), branch: "b".into(), base: "main".into(), tip: None };
        });
        let header = drawn(&mut chat).remove(0);
        assert!(header.contains(" calm-river ") && !header.contains("calm-river ▾"), "{header}");
    }
}
