//! Which screen shows: what a screen asks of the phone ([`Ask`]), the stack of the
//! screens, the one shown last, and where the user is, kept to come back to next time.

use agent_chat_ui::chat::ChatView;
use agent_chat_ui::panel::agent::AgentView;
use code_code_core::events::TestRunId;
use code_code_core::git::DiffRange;
use code_code_core::plugin::TestName;
use code_code_core::plugin::remote::RemoteProjectInfo;
use gpui_kit::{AnyElement, AnyView, App, AppContext as _, Context, Entity, EventEmitter, IntoElement as _, ParentElement as _, Render, SharedString, Styled as _, Subscription, Task, Window, div};
use gpui_kit_material::motion::page_enter;
use loft_protocol::ThreadId;

use super::home::HomeScreen;
use super::inbox::InboxScreen;
use super::network::NetworkScreen;
use super::project::ProjectScreen;
use super::{Phone, added_machine_form, browse, create, file, machine, machine_form, subagent, terminal, test, test_output, thread_form};
use crate::machine::Machine;
use crate::profiles::Place;
use crate::tools::{Target, Terminal};

/// What a screen asks the phone to show.
#[derive(Clone, Debug)]
pub enum Ask {
    /// The screen below.
    Back,
    AddMachine,
    /// The form that changes the name and address of a machine.
    EditMachine(String),
    /// A machine was added: its screen, in place of the form, until it is online.
    Added(String),
    /// The screen of a machine not online yet: what keeps it from being.
    Machine(String),
    /// The machine shown came online: the list it was opened from, which shows it.
    Reached,
    /// The machine was forgotten: the machines.
    Forgotten,
    /// The machine's folders, to open one as a project.
    Browse(String),
    /// The form that makes a project of `kind` on the machine (a SQL server).
    Create { machine: String, kind: String },
    /// A project made from a form: its screen, in place of the form and the folders.
    Created { machine: String, project: RemoteProjectInfo },
    /// The chat of the machine's Lead, in its home folder `home`, above the list of that
    /// machine alone, as the desktop's Projects panel follows the Lead.
    Lead { machine: String, home: String },
    /// A project, on its chat.
    Project { machine: String, project: RemoteProjectInfo },
    /// A project opened from the folders: its screen, in place of them.
    Opened { machine: String, project: RemoteProjectInfo },
    /// A shell of `target`, a project or the workspace of a thread of its chat, on
    /// the whole screen.
    Terminal { machine: String, target: Target, terminal: Terminal },
    /// A test of `target`, on the whole screen: as it ended in `run`, or last when `None`.
    Test { machine: String, target: Target, run: Option<TestRunId>, test: TestName },
    /// What the `command` of run or search `id` of `target` printed, on the whole screen.
    TestOutput { machine: String, target: Target, id: TestRunId, command: String },
    /// A subagent of a chat's thread, on the whole screen.
    Subagent(Entity<AgentView>),
    /// Where a person's new thread of a project works, asked of them as the
    /// project's plugin on `machine` offers it.
    NewThread { machine: String, thread: thread_form::NewThread },
    /// What waits for the user on all the machines.
    Inbox,
    /// The graph of the machines and of who connects to them.
    Network,
    /// The thread of the request of this key, one of the inbox.
    Request(SharedString),
    /// A thread of the chat of `place`, from another chat.
    Thread { place: Place, thread: ThreadId },
    /// Dismiss the workspace form and wait for its thread to open.
    ThreadConfigured,
    /// Return to the draft that was waiting for this workspace, if any.
    ThreadSetupCancelled,
    /// The Git patch for a changed file in this workspace.
    Diff { machine: String, target: Target, path: String, range: Option<DiffRange> },
    /// An editor jump: a place in a file of `target`.
    Navigate { machine: String, target: Target, path: String, line: usize, column: usize },
    /// A file of the machine, at `path` there, from the explorer or
    /// a chat; `target` is the project, or the workspace of a thread of its
    /// chat, it was opened from (`None` from the Lead's chat).
    File { machine: String, target: Option<Target>, path: String },
}

/// A screen of the phone, which asks the phone what to show next.
pub(super) trait PhoneScreen: Render + EventEmitter<Ask> {
    /// Screens with their own page transitions keep navigation controls stationary.
    const ANIMATE_WHOLE_SCREEN: bool = true;

    /// The user sees the screen now, or no longer: another went above it, or
    /// the app went to the background.
    fn set_visible(&mut self, _visible: bool, _cx: &mut Context<Self>) {}

    /// Back, from the system or a header, while the screen shows: whether the
    /// screen went back within itself, else the screen below shows.
    fn go_back(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> bool {
        false
    }
}

/// Tells a screen whether the user sees it ([`PhoneScreen::set_visible`]).
type TellVisible = Box<dyn Fn(bool, &mut App)>;

/// Has a screen go back within itself, if it can ([`PhoneScreen::go_back`]).
type GoBackWithin = Box<dyn Fn(&mut Window, &mut App) -> bool>;

/// A screen on the stack.
pub(super) struct Screen {
    pub view: AnyView,
    animate_whole_screen: bool,
    /// Where the user is on it, to come back to next time.
    place: Option<Place>,
    /// Whether the user sees it, as it was last told.
    visible: bool,
    tell_visible: TellVisible,
    go_back: GoBackWithin,
    _asks: Subscription,
}

impl Screen {
    pub fn content(&self) -> AnyElement {
        if !self.animate_whole_screen {
            return self.view.clone().into_any_element();
        }
        page_enter(("screen", self.view.entity_id()), div().size_full().child(self.view.clone()))
    }

    /// The project or Lead it is, and where; `None` for the other screens.
    fn project(&self) -> Option<(&Place, Entity<ProjectScreen>)> {
        Some((self.place.as_ref()?, self.view.clone().downcast().ok()?))
    }

    /// Whether it is the project or Lead `place`.
    fn is_of(&self, place: &Place) -> bool {
        self.project().is_some_and(|(at, _)| at.is(place))
    }
}

impl Phone {
    /// Show again where the user was: `last`'s machine, its Lead or a project
    /// of it, above the machines.
    pub(super) fn restore(&mut self, last: Place, window: &mut Window, cx: &mut Context<Self>) {
        let ask = match last {
            Place::Machine { machine } => Ask::Machine(machine),
            Place::Lead { machine, home } => Ask::Lead { machine, home },
            Place::Project { machine, project } => Ask::Project { machine, project },
        };
        self.ask(ask, window, cx);
    }

    /// Show what `ask` asks; `None` when it can't be: the machine was forgotten, or no
    /// longer offers it.
    pub(super) fn ask(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) -> Option<()> {
        match ask {
            Ask::Back => {
                if !self.went_back_within(window, cx) {
                    self.pop(cx);
                }
            }
            Ask::ThreadSetupCancelled => {
                self.pop(cx);
                self.cancel_project_switch(cx);
            }
            Ask::ThreadConfigured => self.pop(cx),
            Ask::Inbox => {
                let (fleet, requests, agents) = (self.fleet.clone(), self.requests.clone(), self.agents.clone());
                self.push(cx.new(|cx| InboxScreen::new(fleet, requests, agents, window, cx)), None, window, cx);
            }
            Ask::Network => {
                let fleet = self.fleet.clone();
                self.push(cx.new(|cx| NetworkScreen::new(fleet, cx)), None, window, cx);
            }
            Ask::Thread { place, thread } => self.show_thread(place, thread, window, cx),
            Ask::Request(key) => self.open_request(&key, window, cx),
            Ask::AddMachine => {
                let fleet = self.fleet.clone();
                self.push(cx.new(|cx| machine_form::MachineFormScreen::add(fleet, window, cx)), None, window, cx);
            }
            Ask::EditMachine(id) => {
                let fleet = self.fleet.clone();
                let profile = fleet.read(cx).profiles().machine(&id).cloned();
                match profile {
                    Some(profile) => self.push_here(cx.new(|cx| machine_form::MachineFormScreen::edit(fleet, &profile, window, cx)), window, cx),
                    None => self.push_here(cx.new(|cx| added_machine_form::AddedMachineFormScreen::new(fleet, id, window, cx)), window, cx),
                }
            }
            Ask::Added(machine) => {
                self.pop(cx);
                self.ask(Ask::Machine(machine), window, cx)?;
            }
            Ask::Machine(id) => {
                let machine = self.machine(&id, cx)?;
                if !machine.read(cx).connection().is_online() {
                    let fleet = self.fleet.clone();
                    let screen = cx.new(|cx| machine::MachineScreen::new(fleet, machine, window, cx));
                    self.push(screen, Some(Place::Machine { machine: id }), window, cx);
                }
            }
            Ask::Reached => self.pop(cx),
            Ask::Forgotten => {
                self.keep_screens(1, cx);
                self.left.clear();
                self.visited(cx);
            }
            Ask::Browse(id) => {
                let machine = self.machine(&id, cx)?;
                self.push_here(cx.new(|cx| browse::BrowseScreen::new(machine, cx)), window, cx);
            }
            Ask::NewThread { machine: id, thread } => {
                let machine = self.machine(&id, cx)?;
                let question = thread_form::first_question(&thread.choices)?;
                self.push_here(cx.new(|cx| thread_form::ThreadFormScreen::new(machine, thread, question, window, cx)), window, cx);
            }
            Ask::Create { machine: id, kind } => {
                let machine = self.machine(&id, cx)?;
                let seen = machine.read(cx).session()?;
                let (_, form) = seen.welcome().forms.iter().find(|(offered, _)| *offered == kind).cloned()?;
                self.push_here(cx.new(|cx| create::CreateScreen::new(machine, seen, kind, form, window, cx)), window, cx);
            }
            Ask::Created { machine, project } => {
                self.pop(cx);
                self.ask(Ask::Opened { machine, project }, window, cx)?;
            }
            Ask::Lead { machine: id, home } => {
                let machine = self.machine(&id, cx)?;
                self.list_machine(&machine, window, cx);
                let place = Place::Lead { machine: id, home: home.clone() };
                let chats = self.fleet.read(cx).chats().clone();
                self.push(cx.new(|cx| ProjectScreen::lead(machine, home, chats, window, cx)), Some(place), window, cx);
            }
            Ask::Project { machine: id, project } => {
                let machine = self.machine(&id, cx)?;
                self.open_project(machine, project, None, window, cx);
            }
            Ask::Opened { machine, project } => {
                self.pop(cx);
                self.ask(Ask::Project { machine, project }, window, cx)?;
            }
            Ask::Terminal { machine: id, target, terminal } => {
                let machine = self.machine(&id, cx)?;
                self.push_here(cx.new(|cx| terminal::TerminalScreen::new(machine, target, terminal, window, cx)), window, cx);
            }
            Ask::Test { machine: id, target, run, test } => {
                let machine = self.machine(&id, cx)?;
                self.push_here(cx.new(|_| test::TestScreen::new(machine, target, run, test)), window, cx);
            }
            Ask::TestOutput { machine: id, target, id: output, command } => {
                let machine = self.machine(&id, cx)?;
                self.push_here(cx.new(|cx| test_output::TestOutputScreen::new(machine, target, output, command, window, cx)), window, cx);
            }
            Ask::Subagent(subagent) => self.push_here(cx.new(|cx| subagent::SubagentScreen::new(subagent, cx)), window, cx),
            Ask::Diff { machine: id, target, path, range } => {
                let machine = self.machine(&id, cx)?;
                self.push_here(cx.new(|cx| file::FileScreen::diff(machine, target, path, range, window, cx)), window, cx);
            }
            Ask::Navigate { machine: id, target, path, line, column } => {
                let machine = self.machine(&id, cx)?;
                let place = self.place();
                if self.shows_jump(cx) {
                    self.keep_screens(self.screens.len() - 1, cx);
                }
                self.push(cx.new(|cx| file::FileScreen::new(machine, Some(target), path, Some((line, column)), window, cx)), place, window, cx);
            }
            Ask::File { machine: id, target, path } => {
                let machine = self.machine(&id, cx)?;
                self.push_here(cx.new(|cx| file::FileScreen::new(machine, target, path, None, window, cx)), window, cx);
            }
        }
        Some(())
    }

    /// Whether the file of an editor jump shows: the next one takes its place.
    fn shows_jump(&self, cx: &App) -> bool {
        let shown = self.screens.last().and_then(|screen| screen.view.clone().downcast::<file::FileScreen>().ok());
        shown.is_some_and(|file| file.read(cx).is_jump())
    }

    /// Show the list of `machine` alone, unless it shows already.
    fn list_machine(&mut self, machine: &Entity<Machine>, window: &mut Window, cx: &mut Context<Self>) {
        if self.shown_home().is_some_and(|home| home.read(cx).is_of(machine)) {
            return;
        }
        let (fleet, agents, requests, root) = (self.fleet.clone(), self.agents.clone(), self.requests.clone(), Some(machine.clone()));
        self.push(cx.new(|cx| HomeScreen::new(fleet, agents, requests, root, cx)), None, window, cx);
    }

    /// Machine `id`, connecting to it the first time.
    fn machine(&self, id: &str, cx: &mut Context<Self>) -> Option<Entity<Machine>> {
        self.fleet.update(cx, |fleet, cx| fleet.machine(id, cx))
    }

    /// Show `thread` in the chat of `place`: in its screen when the user is on it, else in
    /// one above the machines, whatever they came from, so that Back leads there. A chat
    /// left this way comes back with the drafts in it.
    pub(super) fn show_thread(&mut self, place: Place, thread: ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        self.close_drawer(cx);
        self.cancel_project_switch(cx);
        let Some(machine) = self.machine(place.machine(), cx) else {
            return;
        };
        if let Some(index) = self.screens.iter().rposition(|screen| screen.is_of(&place)) {
            self.keep_screens(index + 1, cx);
            self.visited(cx);
        } else {
            self.leave_chats(cx);
            match self.left.iter().rposition(|screen| screen.is_of(&place)) {
                Some(index) => {
                    let screen = self.left.remove(index);
                    if matches!(place, Place::Lead { .. }) {
                        self.list_machine(&machine, window, cx);
                    }
                    self.screens.push(screen);
                    self.visited(cx);
                }
                None => self.restore(place.clone(), window, cx),
            }
        }
        let Some((_, screen)) = self.shown_project().filter(|(at, _)| at.is(&place)) else {
            return;
        };
        screen.update(cx, |project, cx| project.open_thread(thread, window, cx));
    }

    /// Leave the screens above the machines, keeping the chats among them, each on its
    /// list when it shows a new thread with nothing in it.
    fn leave_chats(&mut self, cx: &mut Context<Self>) {
        for mut screen in self.screens.split_off(1) {
            if screen.visible {
                screen.visible = false;
                (screen.tell_visible)(false, cx);
            }
            if let Some((_, project)) = screen.project() {
                project.update(cx, |project, cx| project.leave_unused_thread(cx));
                self.left.push(screen);
            }
        }
    }

    /// Show `screen` above the others, the user staying where they are.
    pub(super) fn push_here<S: PhoneScreen>(&mut self, screen: Entity<S>, window: &mut Window, cx: &mut Context<Self>) {
        self.push(screen, self.place(), window, cx);
    }

    /// Show `screen` above the others, the user at `place` on it.
    pub(super) fn push<S: PhoneScreen>(&mut self, screen: Entity<S>, place: Option<Place>, window: &mut Window, cx: &mut Context<Self>) {
        let asks = cx.subscribe_in(&screen, window, |phone, _, ask: &Ask, window, cx| {
            phone.ask(ask.clone(), window, cx);
        });
        let told = screen.downgrade();
        let tell_visible = Box::new(move |visible: bool, cx: &mut App| {
            let _ = told.update(cx, |screen, cx| screen.set_visible(visible, cx));
        });
        let backed = screen.downgrade();
        let go_back = Box::new(move |window: &mut Window, cx: &mut App| backed.update(cx, |screen, cx| screen.go_back(window, cx)).unwrap_or(false));
        self.screens.push(Screen { view: screen.into(), animate_whole_screen: S::ANIMATE_WHOLE_SCREEN, place, visible: false, tell_visible, go_back, _asks: asks });
        self.visited(cx);
    }

    /// Have the screen shown go back within itself: whether it did.
    fn went_back_within(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.screens.last().is_some_and(|screen| (screen.go_back)(window, cx))
    }

    /// Leave the screen shown for the one below; the first one stays. The chats left for
    /// others are over once the user is back on a list of machines.
    pub(super) fn pop(&mut self, cx: &mut Context<Self>) {
        if self.screens.len() > 1 {
            self.keep_screens(self.screens.len() - 1, cx);
            if self.shown_home().is_some() {
                self.left.clear();
            }
            self.visited(cx);
        }
    }

    /// Leave the screens above the first `count`, each told the user no longer sees it.
    fn keep_screens(&mut self, count: usize, cx: &mut Context<Self>) {
        for screen in self.screens.drain(count..) {
            if screen.visible {
                (screen.tell_visible)(false, cx);
            }
        }
    }

    /// Tell each screen whether the user sees it: the one shown, while the app
    /// is in the foreground.
    pub(super) fn tell_visible(&mut self, cx: &mut Context<Self>) {
        let shown = self.screens.len().saturating_sub(1);
        let active = self.active;
        for (ix, screen) in self.screens.iter_mut().enumerate() {
            let visible = active && ix == shown;
            if screen.visible != visible {
                screen.visible = visible;
                (screen.tell_visible)(visible, cx);
            }
        }
    }

    /// Where the user is.
    pub(super) fn place(&self) -> Option<Place> {
        self.screens.last().and_then(|screen| screen.place.clone())
    }

    /// The list of the machines, or of one, while the user is on it; `None` on another screen.
    pub(super) fn shown_home(&self) -> Option<Entity<HomeScreen>> {
        self.screens.last()?.view.clone().downcast().ok()
    }

    /// Whether the user is on the list of what waits for them.
    pub(super) fn shows_inbox(&self) -> bool {
        self.screens.last().is_some_and(|screen| screen.view.clone().downcast::<InboxScreen>().is_ok())
    }

    /// The project or Lead the user is on, and where that is; `None` on another screen.
    pub(super) fn shown_project(&self) -> Option<(&Place, Entity<ProjectScreen>)> {
        self.screens.last()?.project()
    }

    /// The chat of the project or Lead the user is on, and where that is.
    pub(super) fn shown_chat(&self, cx: &App) -> Option<(&Place, Entity<ChatView>)> {
        let (place, project) = self.shown_project()?;
        Some((place, project.read(cx).chat_view()?.clone()))
    }

    /// The screen shown changed: kept for next time, told the user sees it, and drawn. The
    /// user went elsewhere than to the thread a link is still to open.
    fn visited(&mut self, cx: &mut Context<Self>) {
        self.linked = None;
        let place = self.place();
        self.fleet.update(cx, |fleet, _| fleet.visit(place));
        self.refresh_thread_switch(cx);
        self.tell_visible(cx);
        cx.notify();
    }
}

/// A visible project or file accepts explicit editor jumps. No document or
/// terminal subscription is needed, and Back cancels the watch locally.
pub(super) fn follow_navigation<S: PhoneScreen>(machine: &Entity<Machine>, target: Target, cx: &mut Context<S>) -> Task<()> {
    let machine = machine.clone();
    cx.spawn(async move |this, cx| {
        loop {
            let path = target.project.path.clone();
            let thread = target.thread.as_ref().map(|t| (t.id.clone(), t.revision));
            let opening = machine.read_with(cx, |machine, _| {
                machine.with_session(move |session| async move { session.watch_navigation(path, thread).await })
            });
            let Ok(mut watch) = opening.await else {
                return;
            };
            if let Some((path, line, column)) = watch.next_location().await {
                let _ = this.update(cx, |_, cx| {
                    let machine = machine.read(cx).id().to_owned();
                    cx.emit(Ask::Navigate { machine, target: target.clone(), path: path.to_string_lossy().into_owned(), line, column });
                });
                return;
            }
        }
    })
}
