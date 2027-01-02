//! The chats with coding agents: agent-chat's terminal chat (`agent-chat-tui`) in the Lead
//! panel (a machine's Lead's) and the Chat panel (the project shown's), as the desktop
//! places its own (`code-code-gui`'s `shell/chats`). Here: which chats are open and which
//! of them each panel shows. What a chat asks of the window is done in `app/chats.rs`.

mod agent_chat;
mod notice;
mod watch;

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use agent_chat_model::active::{ActiveDot, DotState, LeadOf, ThreadSet};
use agent_chat_model::closing::ClosingThreads;
use agent_chat_model::outbox::Outbox;
use agent_chat_model::scope::{ChatScope, CreationState};
use agent_chat_model::threads::{closing_as_idle, row_title};
use agent_chat_tui::{Chat, News, RING_TURNS, Store, StoreEvent};
use code_code_chat::kept::KeptChat;
use code_code_chat::link::Opener;
use code_code_core::Ide;
use code_code_core::ide::{ChatSelection, ProjectEntry, ProjectRef};
use code_code_core::kept_chats::ChatOwner;
use code_code_core::plugin::remote::Connection;
use code_code_core::runtime::{self, Model, Task};
use code_code_tui_kit::theme;
use loft_protocol::ThreadId;
use ratatui::layout::Rect;
use ratatui::style::Style;
use smol::channel::Sender;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::app::{Action, Message};
use crate::bars::{self, ThreadSwitch};
use crate::layout::Panel;
use crate::ui::{Painter, Spot, text};
use agent_chat::AgentChat;
pub use agent_chat::shown_thread;
pub use notice::Notice;
use watch::Watch;

/// Whose chat a chat is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ChatOf {
    /// The Lead's of a machine: this one for `None`.
    Lead(Option<String>),
    Project(ProjectRef),
}

impl ChatOf {
    /// The machine the chat's agents work on; `None` for this one.
    pub fn machine(&self) -> &Option<String> {
        match self {
            ChatOf::Lead(machine) => machine,
            ChatOf::Project(project) => &project.machine,
        }
    }
}

/// A chat as it is opened.
struct Opening {
    of: ChatOf,
    scope: ChatScope,
    kept: KeptChat,
    /// The folder its agents work in, on its machine.
    dir: String,
}

/// A thread of a chat listed among those of the others.
pub struct ThreadRow {
    pub of: ChatOf,
    /// What its project, or its Lead, is called.
    pub owner: String,
    pub dot: ActiveDot,
}

/// The project shown and the thread it shows, as the user left them for a Lead's thread.
struct LeftProject {
    project: Option<ProjectRef>,
    thread: Option<String>,
}

/// What shows in place of the thread `closing` of the chat of `of`, which its panel showed,
/// while that one closes.
struct StandIn {
    of: ChatOf,
    closing: ThreadId,
    /// `None` when no thread shows.
    shown: Option<(ChatOf, ThreadId)>,
}

/// Passes on what a chat's connection brings, until it is dropped: the connection ends
/// then.
struct Feed {
    /// Tells the news of this connection from the others'.
    id: u64,
    _forwarding: Task<()>,
}

pub struct Chats {
    ide: Model<Ide>,
    /// How the chats reach the host of each machine: through the engine.
    opener: Opener,
    /// Where the chats' news go: among what the app waits for.
    messages: Sender<Message>,
    /// The chat of each Lead and project shown since the app started, kept with its
    /// thread, what is typed in it and its connection.
    open: HashMap<ChatOf, AgentChat>,
    /// How the threads of every chat stand, open here or not.
    watch: Watch,
    /// The project whose chat the Chat panel shows; `None` while it is hidden.
    shown: Option<ProjectRef>,
    /// Why the editor area does not show the workspace of the thread shown, and of which
    /// project's chat that thread is.
    pub notice: Option<(ProjectRef, Notice)>,
    feeds: u64,
    /// What the project shown was when the user chose a Lead's thread, the one used last
    /// until they show another project or thread.
    left: Option<LeftProject>,
    /// The threads closing, which every chat and list leaves out.
    closing: ClosingThreads,
    /// What was written in the chats and their hosts have not confirmed.
    outbox: Outbox,
    stand_in: Option<StandIn>,
}

impl Chats {
    pub fn new(ide: Model<Ide>, messages: Sender<Message>, outbox: Outbox) -> Self {
        let opener = Opener::new(&ide);
        Self { ide, opener, messages, open: HashMap::new(), watch: Watch::default(), shown: None, notice: None, feeds: 0, left: None, closing: ClosingThreads::default(), outbox, stand_in: None }
    }

    /// Follow what the engine shows now, and do what it asks of the chat of the project
    /// shown.
    pub fn follow(&mut self, selection: Option<ChatSelection>) {
        if selection.is_some() {
            self.notice = None;
        }
        {
            let ide = self.ide.read();
            self.open.retain(|of, _| match of {
                ChatOf::Lead(machine) => machine.as_ref().is_none_or(|name| ide.machine(name).is_some()),
                ChatOf::Project(project) => ide.index_of(project).is_ok(),
            });
        }
        self.follow_lead();
        self.follow_project(selection);
        self.watch_machines();
    }

    /// Open the chat of the Lead shown, once its machine can be reached.
    fn follow_lead(&mut self) {
        let opening = {
            let ide = self.ide.read();
            let machine = ide.lead_machine();
            let visible = Panel::Lead.is_visible(&ide.window());
            let reached = machine.is_none_or(|machine| machine.connection() == Connection::Online);
            let machine = machine.map(|machine| machine.name());
            let dir = ide.lead_dir(machine.as_deref()).ok().filter(|_| visible && reached);
            dir.map(|dir| self.opening_of_lead(machine, dir.to_string_lossy().into_owned()))
        };
        if let Some(opening) = opening {
            self.open_chat(opening);
        }
    }

    fn opening_of_lead(&self, machine: Option<String>, dir: String) -> Opening {
        let kept = KeptChat::new(self.ide.clone(), machine.clone(), dir.clone(), ChatOwner::Lead);
        Opening { of: ChatOf::Lead(machine), scope: ChatScope::Lead, kept, dir }
    }

    fn opening_of_project(&self, project: &ProjectEntry) -> Opening {
        let scope = scope_of(project);
        let kept = KeptChat::of_project(self.ide.clone(), project);
        Opening { of: ChatOf::Project(project.reference()), scope, kept, dir: project.dir().to_string_lossy().into_owned() }
    }

    /// Show the chat of the project shown while the Chat panel does, and have it show what
    /// `selection` says.
    fn follow_project(&mut self, selection: Option<ChatSelection>) {
        let (active, visible) = {
            let ide = self.ide.read();
            let active = ide.active().filter(|&ix| ide.projects()[ix].tests_of().is_none());
            (active.map(|ix| (ix, self.opening_of_project(&ide.projects()[ix]))), ide.chat_shown().is_some())
        };
        let project = active.as_ref().map(|(ix, _)| self.ide.read().projects()[*ix].reference());
        let before = std::mem::replace(&mut self.shown, project.clone().filter(|_| visible));
        let reveals = matches!(selection, Some(ChatSelection::Reveal(_) | ChatSelection::Open(_)));
        if let Some((ix, opening)) = active.filter(|_| visible || reveals) {
            let of = opening.of.clone();
            self.open_chat(opening);
            if before != project
                && let Some(chat) = self.open.get_mut(&of)
            {
                if visible {
                    chat.chat.store.panel_shown();
                }
                chat.propose_new_threads(&self.ide, ix, of, self.messages.clone());
            }
        }
        if let (Some(selection), Some(chat)) = (selection, project.and_then(|project| self.open.get_mut(&ChatOf::Project(project)))) {
            chat.select(selection);
        }
    }

    /// Open the chat of `opening`, unless it is open, at the thread it showed last.
    fn open_chat(&mut self, opening: Opening) {
        if self.open.contains_key(&opening.of) {
            return;
        }
        let of = opening.of.clone();
        let place = self.opener.place(of.machine().clone());
        let (chat, news) = AgentChat::connect(opening, place, self.closing.clone(), self.outbox.clone());
        let feed = self.feed(news);
        self.open.insert(of, chat.fed_by(feed));
    }

    /// Have `news` arrive among what the app waits for.
    fn feed(&mut self, mut news: UnboundedReceiver<News>) -> Feed {
        self.feeds += 1;
        let (id, messages) = (self.feeds, self.messages.clone());
        let forwarding = runtime::spawn(async move {
            while let Some(news) = news.recv().await {
                if messages.send(Message::Chat(id, news)).await.is_err() {
                    return;
                }
            }
        });
        Feed { id, _forwarding: forwarding }
    }

    /// Show the project at `ix` with the thread it showed last, as the last session left
    /// it, even while the Chat panel is hidden.
    pub fn restore(&mut self, ix: usize, thread: String) {
        let opening = self.opening_of_project(&self.ide.read().projects()[ix]);
        let of = opening.of.clone();
        self.open_chat(opening);
        if let Some(chat) = self.open.get_mut(&of) {
            chat.chat.store.select_thread(ThreadId(thread));
        }
    }

    /// Take what the connection `feed` brought.
    pub fn take(&mut self, feed: u64, news: News) {
        match self.open.values_mut().find(|chat| chat.is_fed_by(feed)) {
            Some(chat) => chat.chat.take(news),
            None => self.watch.take(feed, news),
        }
    }

    pub fn set_creation(&mut self, of: &ChatOf, creation: CreationState) {
        if let Some(chat) = self.chat(of) {
            chat.store.set_creation(creation);
        }
    }

    /// The chat of `of`, once it opened here.
    pub fn chat(&mut self, of: &ChatOf) -> Option<&mut Chat> {
        self.open.get_mut(of).map(|open| &mut open.chat)
    }

    /// What the chats ask the window to do, since the last time. The threads they show are
    /// remembered first.
    pub fn take_events(&mut self) -> Vec<(ChatOf, StoreEvent)> {
        let mut asked = Vec::new();
        self.watch.follow_outbox();
        for (of, open) in &mut self.open {
            open.chat.store.follow_outbox();
            open.remember_shown();
            asked.extend(open.chat.take_events().into_iter().map(|event| (of.clone(), event)));
        }
        asked
    }

    /// Whose chat `panel` shows.
    pub fn shown_in(&self, panel: Panel) -> Option<ChatOf> {
        match panel {
            Panel::Lead => Some(ChatOf::Lead(self.ide.read().lead_machine().map(|machine| machine.name()))),
            Panel::Chat => self.shown.clone().map(ChatOf::Project),
            _ => None,
        }
    }

    pub fn chat_in(&mut self, panel: Panel) -> Option<&mut Chat> {
        let of = self.shown_in(panel)?;
        self.chat(&of)
    }

    /// When the chats of `panels`, and the dots of the threads, are to be drawn again although
    /// nothing happens.
    pub fn wake_after(&mut self, panels: impl Iterator<Item = Panel>) -> Option<Duration> {
        let waits = self.active_threads().iter().any(|row| row.dot.state.waits);
        panels.filter_map(|panel| self.chat_in(panel)?.wake_after()).chain(waits.then_some(RING_TURNS)).min()
    }

    pub fn draw(&mut self, painter: &mut Painter, panel: Panel, area: Rect, has_keyboard: bool) {
        let lead = self.ide.read().lead_machine().map(|machine| (machine.name(), machine.connection())).filter(|_| panel == Panel::Lead);
        if let Some((machine, connection)) = lead.filter(|(_, connection)| *connection != Connection::Online) {
            return draw_away(painter, area, &machine, &connection, has_keyboard);
        }
        painter.hits.add(area, Spot::Chat(panel));
        let (title, missing) = match panel {
            Panel::Lead => ("Lead", "The Lead's agents have no home folder to work in"),
            _ => ("Chat", "Open a project first: its chat's agents work in its folder."),
        };
        let pointer = painter.pointer;
        let lead = {
            let ide = self.ide.read();
            LeadOf::of(ide.is_known_test_machine(ide.lead_machine().map(|machine| machine.name()).as_deref()))
        };
        match self.chat_in(panel) {
            Some(chat) => {
                chat.set_lead(lead);
                if let Some(caret) = chat.draw(painter.buffer, area, pointer, has_keyboard) {
                    painter.caret = Some(caret);
                }
            }
            None => {
                bars::header(painter, area, title, has_keyboard);
                draw_centered(painter, area, area.y + area.height / 3, missing);
            }
        }
    }

    // The threads of every chat.

    /// Hear how the threads stand on this machine and on those reached: hearing of them
    /// connects to none.
    fn watch_machines(&mut self) {
        let machines: Vec<Option<String>> = {
            let ide = self.ide.read();
            let online = ide.machines().iter().filter(|entry| entry.machine().connection() == Connection::Online);
            std::iter::once(None).chain(online.map(|entry| Some(entry.name()))).collect()
        };
        self.watch.keep(&machines);
        for machine in machines {
            if self.watch.has(&machine) {
                continue;
            }
            let (store, news) = watch::connect(self.opener.place(machine.clone()), self.closing.clone(), self.outbox.clone());
            let feed = self.feed(news);
            self.watch.add(machine, store, feed);
        }
    }

    /// The active threads of the chat of `project`, one of `ide`'s: the ones held active
    /// first, then the others at work.
    pub fn of_project(&self, project: &ProjectEntry) -> Vec<ActiveDot> {
        self.of_chat(&self.opening_of_project(project), ThreadSet::Active)
    }

    fn of_lead(&self, machine: &Option<String>, set: ThreadSet) -> Vec<ActiveDot> {
        let home = self.ide.read().lead_dir(machine.as_deref());
        let threads = home.map(|home| self.of_chat(&self.opening_of_lead(machine.clone(), home.to_string_lossy().into_owned()), set)).unwrap_or_default();
        let of = LeadOf::of(self.ide.read().is_known_test_machine(machine.as_deref()));
        threads.into_iter().map(|thread| thread.with_lead(of)).collect()
    }

    /// The threads of `set` of the chat `opening` opens.
    fn of_chat(&self, opening: &Opening, set: ThreadSet) -> Vec<ActiveDot> {
        match set {
            ThreadSet::Active => self.watch.dots(&opening.kept, &opening.scope, self.thread_shown(&opening.of)),
            ThreadSet::History => self.watch.history(&opening.kept, &opening.scope),
        }
    }

    /// How the active threads of the Lead of `machine` stand, as the one that tells the most
    /// does; `None` when none has anything to tell.
    pub fn lead_state(&self, machine: &Option<String>) -> Option<DotState> {
        DotState::most_telling(self.of_lead(machine, ThreadSet::Active).into_iter().map(|dot| dot.state))
    }

    fn thread_shown(&self, of: &ChatOf) -> Option<&ThreadId> {
        self.open.get(of).and_then(|open| open.chat.store.selected())
    }

    /// The user chose a thread of the chat of `of`, the one used last from now on.
    pub fn chose(&mut self, of: &ChatOf) {
        self.left = matches!(of, ChatOf::Lead(_)).then(|| self.project_shown());
    }

    fn project_shown(&self) -> LeftProject {
        let ide = self.ide.read();
        LeftProject { project: ide.active().map(|ix| ide.projects()[ix].reference()), thread: ide.selected_thread().map(str::to_owned) }
    }

    /// Whether the project shown is still as `left`; one that showed no thread yet may have
    /// come to show its last one.
    fn is_beside(&self, left: &LeftProject) -> bool {
        let now = self.project_shown();
        now.project == left.project && (left.thread.is_none() || now.thread == left.thread)
    }

    /// The chat the user used last: the project shown's, or the Lead's shown, chosen since.
    fn current(&self) -> Option<ChatOf> {
        match &self.left {
            Some(left) if self.is_beside(left) => self.shown_in(Panel::Lead),
            _ => self.project_shown().project.map(ChatOf::Project),
        }
    }

    /// What the title bar shows of the threads; `None` while no project is shown.
    pub fn switch(&self) -> Option<ThreadSwitch> {
        self.ide.read().active()?;
        Some(ThreadSwitch { working: self.watch.working(), dots: self.active_threads().into_iter().map(|row| row.dot.state).collect() })
    }

    /// The active threads of every project and Lead: the one used last, then the ones
    /// touched last.
    pub fn active_threads(&self) -> Vec<ThreadRow> {
        let mut rows = self.threads(ThreadSet::Active);
        // The chats of the other projects and Leads have a thread to show too.
        let shown = [self.shown_in(Panel::Lead), self.project_shown().project.map(ChatOf::Project)];
        for row in &mut rows {
            row.dot.state.shown &= shown.iter().flatten().any(|of| *of == row.of);
        }
        // Returning to a project can show its thread again without touching it.
        let current = self.current();
        rows.sort_by_key(|row| (!(row.dot.state.shown && current.as_ref() == Some(&row.of)), Reverse(row.dot.touched_at_ms)));
        rows
    }

    /// The threads of every project and Lead that are not among the `active`, the one
    /// touched last first.
    pub fn closed_threads(&self, active: &[ThreadRow]) -> Vec<ThreadRow> {
        let active: HashSet<_> = active.iter().map(|row| (row.of.machine(), &row.dot.id)).collect();
        let mut rows = self.threads(ThreadSet::History);
        rows.retain(|row| !active.contains(&(row.of.machine(), &row.dot.id)));
        rows.sort_by_key(|row| Reverse(row.dot.touched_at_ms));
        rows
    }

    /// The threads of `set` of the chats of the projects, then of the Leads.
    fn threads(&self, set: ThreadSet) -> Vec<ThreadRow> {
        let ide = self.ide.read();
        let on = |machine: &Option<String>| machine.as_ref().map(|machine| format!(" · {machine}")).unwrap_or_default();
        let mut rows = Vec::new();
        for project in ide.projects() {
            let reference = project.reference();
            let owner = format!("{}{}", project.name(), on(&reference.machine));
            let dots = self.of_chat(&self.opening_of_project(project), set);
            rows.extend(dots.into_iter().map(|dot| ThreadRow { of: ChatOf::Project(reference.clone()), owner: owner.clone(), dot }));
        }
        for machine in self.watch.machines() {
            let owner = format!("Lead{}", on(machine));
            rows.extend(self.of_lead(machine, set).into_iter().map(|dot| ThreadRow { of: ChatOf::Lead(machine.clone()), owner: owner.clone(), dot }));
        }
        // Older threads in a shared folder may belong to two projects.
        let mut seen = HashSet::new();
        rows.retain(|row| seen.insert((row.of.machine().clone(), row.dot.id.clone())));
        rows
    }

    /// The active threads neither shown nor at work, in the order to close them in.
    pub fn idle_threads(&self) -> Vec<(ChatOf, ThreadId)> {
        let idle = closing_as_idle(self.active_threads(), |row| (&row.dot.id, row.dot.started_by.as_ref()), |row| row.dot.state.can_close_as_idle());
        idle.into_iter().map(|row| (row.of, row.dot.id)).collect()
    }

    /// What the thread `id` of the chat of `of` is titled.
    pub fn title_of(&mut self, of: &ChatOf, id: &ThreadId) -> String {
        self.stores_of(of).find_map(|store| store.thread(id).map(|thread| row_title(thread).to_owned())).unwrap_or_default()
    }

    /// Have the chat of the Lead of `machine` show `thread`, as soon as it opens.
    pub fn show_in_lead(&mut self, machine: &Option<String>, thread: ThreadId) -> anyhow::Result<()> {
        if let Some(chat) = self.chat(&ChatOf::Lead(machine.clone())) {
            chat.store.select_thread(thread);
            return Ok(());
        }
        let home = self.ide.read().lead_dir(machine.as_deref())?;
        self.opening_of_lead(machine.clone(), home.to_string_lossy().into_owned()).kept.set_thread(Some(&thread));
        Ok(())
    }

    /// The user closes the thread `id` of the chat of `of`, open here or not: nothing shows
    /// it any more, nor those that close with it, until [`Self::answered_close`].
    pub fn starts_closing(&mut self, of: &ChatOf, id: &ThreadId) {
        if let Some(store) = self.stores_of(of).next() {
            store.starts_closing(id);
        }
    }

    /// The clients that list the threads of the chat of `of`: that of the chat, when it is
    /// open here, and the one that watches its machine.
    fn stores_of(&mut self, of: &ChatOf) -> impl Iterator<Item = &mut Store> {
        let chat = self.open.get_mut(of).map(|open| &mut open.chat.store);
        chat.into_iter().chain(self.watch.store_mut(of.machine()))
    }

    /// Whether the thread `id` of the chat of `of`, whose close started, was not opened again
    /// since.
    pub fn close_is_wanted(&mut self, of: &ChatOf, id: &ThreadId) -> bool {
        self.stores_of(of).any(|store| store.close_is_wanted(id))
    }

    /// The close of the thread `id` of the chat of `of` is over: it `closed`, or stays open.
    pub fn answered_close(&mut self, of: &ChatOf, id: &ThreadId, closed: bool) {
        for store in self.stores_of(of) {
            store.answered_close(id, closed);
        }
        if closed {
            self.stand_in.take_if(|stand_in| stand_in.of == *of);
        }
    }

    /// Ask the machine of the chat of `of` to call its thread `id` `title`, which it is from
    /// now on in every list, until [`Self::answered_rename`]; the future says why the machine
    /// did not. `None` when that is not watched.
    pub fn rename_thread(&mut self, of: &ChatOf, id: &ThreadId, title: String) -> Option<impl Future<Output = Result<(), String>> + use<>> {
        let renaming = self.watch.store_mut(of.machine())?.renaming(id.clone(), title.clone());
        for store in self.stores_of(of) {
            store.starts_renaming(id, &title);
        }
        Some(renaming)
    }

    /// The rename of the thread `id` of the chat of `of` is over: its host took the title, or
    /// it has the one before.
    pub fn answered_rename(&mut self, of: &ChatOf, id: &ThreadId, taken: bool) {
        for store in self.stores_of(of) {
            store.answered_rename(id, taken);
        }
    }

    /// The panel of the chat of `of` shows `shown` (nothing for `None`) in place of the
    /// thread `closing`.
    pub fn stands_in(&mut self, of: ChatOf, closing: ThreadId, shown: Option<(ChatOf, ThreadId)>) {
        self.stand_in = Some(StandIn { of, closing, shown });
    }

    /// The thread to show again, and whose it is: the one shown until it was to close, which
    /// stays open, unless the user went elsewhere since.
    pub fn stays_open(&mut self) -> Option<(ChatOf, ThreadId)> {
        let StandIn { of, closing, shown } = self.stand_in.take_if(|stand_in| !self.closing.has(&stand_in.closing))?;
        let is_still_shown = match &shown {
            Some((of, thread)) => self.thread_shown(of).is_none_or(|now| now == thread) && self.shows_chat_of(of),
            None => self.thread_shown(&of).is_none() && (matches!(of, ChatOf::Lead(_)) || self.shown.is_none()),
        };
        is_still_shown.then_some((of, closing))
    }

    fn shows_chat_of(&self, of: &ChatOf) -> bool {
        [Panel::Lead, Panel::Chat].into_iter().any(|panel| self.shown_in(panel).as_ref() == Some(of))
    }

    /// Ask the machine of the chat of `of` to close its active thread `id`, open here or not,
    /// with everything it started: the future says what still runs, for which it stays open
    /// unless `stop`. `None` when that chat is gone.
    pub fn close_thread(&self, of: &ChatOf, id: &ThreadId, stop: bool) -> Option<impl Future<Output = anyhow::Result<Vec<String>>> + use<>> {
        let opening = {
            let ide = self.ide.read();
            match of {
                ChatOf::Project(project) => ide.index_of(project).ok().map(|ix| self.opening_of_project(&ide.projects()[ix])),
                ChatOf::Lead(machine) => ide.lead_dir(machine.as_deref()).ok().map(|dir| self.opening_of_lead(machine.clone(), dir.to_string_lossy().into_owned())),
            }
        }?;
        Some(opening.kept.close(id.clone(), stop))
    }
}

/// Whose threads the chat of `project` lists and makes.
fn scope_of(project: &ProjectEntry) -> ChatScope {
    ChatScope::Project { project_path: project.path().to_string_lossy().into_owned() }
}

/// Say that the Lead's `machine` is being reached, or is out of reach, with a way to
/// connect again.
fn draw_away(painter: &mut Painter, area: Rect, machine: &str, connection: &Connection, has_keyboard: bool) {
    bars::header(painter, area, "Lead", has_keyboard);
    let y = area.y + area.height / 3;
    let Connection::Offline(reason) = connection else {
        return draw_centered(painter, area, y, &format!("Connecting to {machine}…"));
    };
    draw_centered(painter, area, y, &format!("{machine} cannot be reached: {reason}"));
    let label = " Reconnect ";
    let x = area.x + area.width.saturating_sub(text::width(label) as u16) / 2;
    painter.button(x, area.bottom().saturating_sub(area.height / 3), label, Style::new().fg(theme::BRIGHT).bg(theme::STATUS), Action::ConnectMachine(machine.to_string()));
}

/// Write `says` in the middle of `area`, from row `y` down.
fn draw_centered(painter: &mut Painter, area: Rect, y: u16, says: &str) {
    let columns = area.width.saturating_sub(4);
    for (line, y) in text::wrap(says, usize::from(columns)).iter().zip(y..area.bottom()) {
        let x = area.x + area.width.saturating_sub(text::width(line) as u16) / 2;
        painter.text(x, y, columns, line, theme::MUTED);
    }
}
