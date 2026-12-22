//! The phone's screens, one above the other: the machines with their
//! projects, as the desktop's Projects panel shows them; a machine's own
//! screen, a folder of it to open, a project (its chat, explorer,
//! changes and run), a Lead's chat, a file. Back returns to the one below; going back never closes
//! anything on the machine. On the first screen, Back pressed twice closes the
//! app, the first time saying so.

mod add;
mod browse;
mod colors;
mod create;
mod drawer;
mod file;
mod form_fields;
mod home;
mod image;
mod machine;
mod notifications;
mod project;
mod project_picker;
mod subagent;
mod terminal;
mod thread_form;
mod ui;

use std::sync::Arc;
use std::time::Duration;

use agent_chat_ui::host::Runtime;
use agent_chat_ui::image_preview::GalleryPage;
use agent_chat_ui::layout::Layout;
use agent_chat_ui::panel::agent::AgentView;
use agent_chat_ui::windows;
use code_code_core::plugin::remote::RemoteProjectInfo;
use code_code_remote_client::Session;
use gpui_kit::base::actions::Cancel;
use gpui_kit::component::{Theme, ThemeMode, WindowExt as _};
use gpui_kit::{
    AnyView, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement, KeystrokeEvent, ParentElement as _, Render, Styled as _, Subscription, Task,
    Window, div,
};
use gpui_kit_material::motion::page_enter;

use self::colors::Palette;
use crate::chats::Chats;
use crate::fleet::Fleet;
use crate::fonts;
use crate::machine::{Connection, Dial, Machine};
use crate::profiles::{Place, Profiles};

/// How long after a Back on the first screen another one closes the app.
const LEAVING: Duration = Duration::from_secs(2);

/// Set the app up for the phone's screens, their connections running on
/// `runtime`, code in the carried [`fonts::MONO`]. Call once at startup,
/// after `gpui_kit::init`.
pub fn init(runtime: Runtime, cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::update(cx, |theme| theme.mono_font_family = fonts::MONO.into());
    colors::apply(cx);
    code_code_touch_kit::init_sheets(cx);
    agent_chat_ui::keymap::apply_embedded(cx);
    windows::init(runtime, cx);
    cx.set_global(Layout::Phone);
}

/// What a screen asks the phone to show.
#[derive(Clone, Debug)]
pub enum Ask {
    /// The screen below.
    Back,
    AddMachine,
    /// A machine was added: its screen, in place of the form, until it is online.
    Added(String),
    /// The screen of a machine not online yet: what keeps it from being.
    Machine(String),
    /// The machine shown came online: the Projects panel, where its band shows it.
    Reached,
    /// The machine was forgotten: the machines.
    Forgotten,
    /// The machine's folders, to open one as a project.
    Browse(String),
    /// The form that makes a project of `kind` on the machine (a SQL server).
    Create { machine: String, kind: String },
    /// A project made from a form: its screen, in place of the form and the folders.
    Created { machine: String, project: RemoteProjectInfo },
    /// The chat of the machine's Lead, in its home folder `home`.
    Lead { machine: String, home: String },
    /// A project, on its chat.
    Project { machine: String, project: RemoteProjectInfo },
    /// A project opened from the folders: its screen, in place of them.
    Opened { machine: String, project: RemoteProjectInfo },
    /// A shell of `target`, a project or the workspace of a thread of its chat, on
    /// the whole screen.
    Terminal { machine: String, target: crate::tools::Target, terminal: crate::tools::Terminal },
    /// A subagent of a chat's thread, on the whole screen.
    Subagent(Entity<AgentView>),
    /// Where a person's new thread of a project works, asked of them as the
    /// project's plugin on `machine` offers it.
    NewThread { machine: String, thread: thread_form::NewThread },
    /// Dismiss the workspace form and wait for its thread to open.
    ThreadConfigured,
    /// Return to the draft that was waiting for this workspace, if any.
    ThreadSetupCancelled,
    /// The Git patch for a changed file in this workspace.
    Diff { machine: String, target: crate::tools::Target, path: String },
    /// A file of the machine, at `path` there, from the explorer or
    /// a chat; `target` is the project, or the workspace of a thread of its
    /// chat, it was opened from (`None` from the Lead's chat).
    Navigate { machine: String, target: crate::tools::Target, path: String, line: usize, column: usize },
    File { machine: String, target: Option<crate::tools::Target>, path: String },
}

/// A visible project or file accepts explicit editor jumps. No document or
/// terminal subscription is needed, and Back cancels the watch locally.
fn follow_navigation<S: PhoneScreen>(machine: &Entity<Machine>, target: crate::tools::Target, cx: &mut Context<S>) -> Task<()> {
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
                    let machine = machine.read(cx).profile().id.clone();
                    cx.emit(Ask::Navigate { machine, target: target.clone(), path: path.to_string_lossy().into_owned(), line, column });
                });
                return;
            }
        }
    })
}

/// What the phone needs from its platform.
pub struct Setup {
    pub profiles: Profiles,
    /// What it keeps of its chats: their active threads, the thread each shows.
    pub chats: Chats,
    /// How it reaches machines: over SSH, as this device.
    pub dial: Arc<dyn Dial>,
    /// Where the work with the machines runs.
    pub runtime: Runtime,
}

/// A screen of the phone, which asks the phone what to show next.
trait PhoneScreen: Render + EventEmitter<Ask> {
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

/// What fills the phone's screen.
pub struct Phone {
    fleet: Entity<Fleet>,
    home: Entity<home::HomeScreen>,
    drawer: drawer::Drawer,
    notices: Vec<notifications::Notice>,
    notice_timer: Option<(gpui_kit::SharedString, Task<()>)>,
    /// The screens, the one shown last.
    screens: Vec<Screen>,
    /// Whether the app is in the foreground.
    active: bool,
    /// Holds the keys while no field of a screen does.
    focus: FocusHandle,
    /// Runs for [`LEAVING`] after a Back on the first screen: meanwhile a
    /// toast says that another one closes the app.
    leaving: Option<Task<()>>,
    /// Tries the machines not reached again when the app comes back to the foreground.
    _foreground: Subscription,
    /// Takes the keys back when the field holding them goes with its screen.
    _focus_lost: Subscription,
    /// Has Back close the dialog or sheet on top, and only it.
    _overlay_back: Subscription,
    /// Handles system Back even when no focused element routes keys through the phone.
    _back: Subscription,
}

/// Tells a screen whether the user sees it ([`PhoneScreen::set_visible`]).
type TellVisible = Box<dyn Fn(bool, &mut App)>;

/// Has a screen go back within itself, if it can ([`PhoneScreen::go_back`]).
type GoBackWithin = Box<dyn Fn(&mut Window, &mut App) -> bool>;

/// A screen on the stack.
struct Screen {
    view: AnyView,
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
    fn content(&self) -> gpui_kit::AnyElement {
        if !self.animate_whole_screen {
            return self.view.clone().into_any_element();
        }
        page_enter(("screen", self.view.entity_id()), div().size_full().child(self.view.clone()))
    }
}

impl Phone {
    /// The phone on the machines of `setup`, connecting to them all, back
    /// where the user was last.
    pub fn new(setup: Setup, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let last = setup.profiles.last().cloned();
        let fleet = cx.new(|cx| {
            let mut fleet = Fleet::new(setup.profiles, setup.chats, setup.dial, setup.runtime);
            fleet.connect_all(cx);
            fleet
        });
        let foreground = cx.observe_window_activation(window, |phone, window, cx| {
            phone.active = window.is_window_active();
            if phone.active {
                phone.resume(cx);
            }
            phone.tell_visible(cx);
        });
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let focus_lost = cx.on_focus_lost(window, |phone, window, cx| {
            let sheet = code_code_touch_kit::bottom_sheet_focus(window, cx);
            sheet.as_ref().unwrap_or(&phone.focus).focus(window, cx);
        });
        let handle = window.window_handle();
        // A sheet's own Escape handler closes it but lets the key continue.
        // Consume Back here so it cannot also leave the screen underneath.
        let overlay_back = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() == handle && is_back(event) && (window.has_active_dialog(cx) || code_code_touch_kit::has_bottom_sheet(window, cx)) {
                window.dispatch_action(Box::new(Cancel), cx);
                cx.stop_propagation();
            }
        });
        // Without focus GPUI starts dispatch above the phone. Let controls handle
        // Escape first, then take any unclaimed Back anywhere in this window.
        let back = cx.observe_keystrokes(move |phone, event, window, cx| {
            if window.window_handle() == handle && event.action.is_none() && is_back(event) {
                phone.back(window, cx);
            }
        });
        let viewer = cx.entity().downgrade();
        cx.set_global(GalleryPage(std::rc::Rc::new(move |gallery, window, cx| {
            let _ = viewer.update(cx, |phone, cx| {
                let screen = cx.new(|cx| image::GalleryScreen::new(gallery, cx));
                phone.push(screen, phone.place(), window, cx);
            });
        })));
        let home = cx.new(|cx| home::HomeScreen::new(fleet.clone(), cx));
        cx.observe(&home, |phone, _, cx| {
            phone.refresh_notices(cx);
            phone.refresh_thread_switch(cx);
        }).detach();
        let mut phone = Self {
            fleet,
            home: home.clone(),
            drawer: drawer::Drawer::default(),
            notices: Vec::new(),
            notice_timer: None,
            screens: Vec::new(),
            active: window.is_window_active(),
            focus,
            leaving: None,
            _foreground: foreground,
            _focus_lost: focus_lost,
            _overlay_back: overlay_back,
            _back: back,
        };
        phone.push(home, None, window, cx);
        if let Some(last) = last {
            phone.restore(last, window, cx);
        }
        phone
    }

    /// The machines the phone knows.
    pub fn fleet(&self) -> &Entity<Fleet> {
        &self.fleet
    }

    /// The system's back (a gesture, the back button): the screen below. On
    /// the first screen, a toast saying that another Back closes the app; that
    /// one, while the toast shows, goes on to the system, which closes it.
    pub fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if self.drawer.active() {
            self.close_drawer(cx);
        } else if self.screens.len() > 1 {
            self.ask(&Ask::Back, window, cx);
        } else if self.leaving.take().is_some() {
            cx.propagate();
        } else {
            self.leaving = Some(cx.spawn(async move |phone, cx| {
                cx.background_executor().timer(LEAVING).await;
                let _ = phone.update(cx, |phone, cx| {
                    phone.leaving = None;
                    cx.notify();
                });
            }));
        }
        cx.notify();
    }

    /// The app came back to the foreground, or the network changed.
    pub fn resume(&mut self, cx: &mut Context<Self>) {
        self.fleet.update(cx, |fleet, cx| fleet.resume(cx));
    }

    /// Show again where the user was: `last`'s machine, its Lead or a project
    /// of it, above the machines.
    fn restore(&mut self, last: Place, window: &mut Window, cx: &mut Context<Self>) {
        let ask = match last {
            Place::Machine { machine } => Ask::Machine(machine),
            Place::Lead { machine, home } => Ask::Lead { machine, home },
            Place::Project { machine, project } => Ask::Project { machine, project },
        };
        self.ask(&ask, window, cx);
    }

    /// Show what `ask` asks.
    fn ask(&mut self, ask: &Ask, window: &mut Window, cx: &mut Context<Self>) {
        match ask.clone() {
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
            Ask::AddMachine => {
                let fleet = self.fleet.clone();
                self.push(cx.new(|cx| add::AddScreen::new(fleet, window, cx)), None, window, cx);
            }
            Ask::Added(machine) => {
                self.pop(cx);
                self.ask(&Ask::Machine(machine), window, cx);
            }
            Ask::Machine(id) => {
                let Some(machine) = self.machine(&id, cx) else {
                    return;
                };
                if matches!(machine.read(cx).connection(), Connection::Connected { .. }) {
                    return;
                }
                let fleet = self.fleet.clone();
                let place = Place::Machine { machine: id };
                self.push(cx.new(|cx| machine::MachineScreen::new(fleet, machine, window, cx)), Some(place), window, cx);
            }
            Ask::Forgotten | Ask::Reached => {
                self.keep_screens(1, cx);
                self.visited(cx);
            }
            Ask::Browse(id) => {
                let Some(machine) = self.machine(&id, cx) else {
                    return;
                };
                let place = self.place();
                self.push(cx.new(|cx| browse::BrowseScreen::new(machine, cx)), place, window, cx);
            }
            Ask::NewThread { machine: id, thread } => {
                let Some(machine) = self.machine(&id, cx) else {
                    return;
                };
                let Some(question) = thread_form::first_question(&thread.choices) else {
                    return;
                };
                let place = self.place();
                let thread = thread.clone();
                self.push(cx.new(|cx| thread_form::ThreadFormScreen::new(machine, thread, question, window, cx)), place, window, cx);
            }
            Ask::Create { machine: id, kind } => {
                let Some(machine) = self.machine(&id, cx) else {
                    return;
                };
                let Some(seen) = machine.read(cx).session() else {
                    return;
                };
                let Some(form) = seen.welcome().forms.iter().find(|(offered, _)| *offered == kind).map(|(_, form)| form.clone()) else {
                    return;
                };
                let place = self.place();
                self.push(cx.new(|cx| create::CreateScreen::new(machine, seen, kind, form, window, cx)), place, window, cx);
            }
            Ask::Created { machine, project } => {
                self.pop(cx);
                self.ask(&Ask::Opened { machine, project }, window, cx);
            }
            Ask::Lead { machine: id, home } => {
                let Some(machine) = self.machine(&id, cx) else {
                    return;
                };
                let place = Place::Lead { machine: id, home: home.clone() };
                let chats = self.fleet.read(cx).chats().clone();
                self.push(cx.new(|cx| project::ProjectScreen::lead(machine, home, chats, window, cx)), Some(place), window, cx);
            }
            Ask::Project { machine: id, project } => {
                let Some(machine) = self.machine(&id, cx) else {
                    return;
                };
                self.open_project(machine, project, None, window, cx);
            }
            Ask::Opened { machine, project } => {
                self.pop(cx);
                self.ask(&Ask::Project { machine, project }, window, cx);
            }
            Ask::Terminal { machine: id, target, terminal } => {
                let Some(machine) = self.machine(&id, cx) else {
                    return;
                };
                let place = self.place();
                self.push(cx.new(|cx| terminal::TerminalScreen::new(machine, target, terminal, window, cx)), place, window, cx);
            }
            Ask::Subagent(subagent) => {
                let place = self.place();
                self.push(cx.new(|cx| subagent::SubagentScreen::new(subagent, cx)), place, window, cx);
            }
            Ask::Diff { machine: id, target, path } => {
                let Some(machine) = self.machine(&id, cx) else {
                    return;
                };
                let place = self.place();
                self.push(cx.new(|cx| file::FileScreen::diff(machine, target, path, window, cx)), place, window, cx);
            }
            Ask::Navigate { machine: id, target, path, line, column } => {
                let Some(machine) = self.machine(&id, cx) else {
                    return;
                };
                let place = self.place();
                if self.screens.last().is_some_and(|s| s.view.clone().downcast::<file::FileScreen>().is_ok_and(|f| f.read(cx).is_jump())) {
                    self.keep_screens(self.screens.len() - 1, cx);
                }
                let screen = cx.new(|cx| file::FileScreen::new(machine, Some(target), path, Some((line, column)), window, cx));
                self.push(screen, place, window, cx);
            }
            Ask::File { machine: id, target, path } => {
                let Some(machine) = self.machine(&id, cx) else {
                    return;
                };
                let place = self.place();
                self.push(cx.new(|cx| file::FileScreen::new(machine, target, path, None, window, cx)), place, window, cx);
            }
        }
    }

    /// Machine `id`, connecting to it the first time.
    fn machine(&self, id: &str, cx: &mut Context<Self>) -> Option<Entity<Machine>> {
        self.fleet.update(cx, |fleet, cx| fleet.machine(id, cx))
    }

    /// Show `screen` above the others, the user at `place` on it.
    fn push<S: PhoneScreen>(&mut self, screen: Entity<S>, place: Option<Place>, window: &mut Window, cx: &mut Context<Self>) {
        let asks = cx.subscribe_in(&screen, window, |phone, _, ask: &Ask, window, cx| phone.ask(ask, window, cx));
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

    /// Leave the screen shown for the one below; the first one stays.
    fn pop(&mut self, cx: &mut Context<Self>) {
        if self.screens.len() > 1 {
            self.keep_screens(self.screens.len() - 1, cx);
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
    fn tell_visible(&mut self, cx: &mut Context<Self>) {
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
    fn place(&self) -> Option<Place> {
        self.screens.last().and_then(|screen| screen.place.clone())
    }

    /// The screen shown changed: kept for next time, told the user sees it, and drawn.
    fn visited(&mut self, cx: &mut Context<Self>) {
        let place = self.place();
        self.fleet.update(cx, |fleet, _| fleet.visit(place));
        self.refresh_thread_switch(cx);
        self.tell_visible(cx);
        cx.notify();
    }
}

impl Render for Phone {
    /// The screen shown, clear of what the system covers: the status bar, the
    /// notch, the home indicator and the keyboard.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let covered = window.insets().effective();
        let (banner_height, banner) = self.notification(&p, window, cx);
        let leaving = self.leaving.is_some().then(|| ui::toast("leaving", "Press back again to exit", covered.bottom, &p));
        div()
            .relative()
            .size_full()
            .flex().flex_col()
            .track_focus(&self.focus)
            .on_action(cx.listener(|phone, _: &agent_chat_ui::workspace::ShowActiveThreads, _, cx| phone.open_drawer(cx)))
            .pt(covered.top)
            .pb(covered.bottom)
            .pl(covered.left)
            .pr(covered.right)
            .bg(p.background)
            .text_color(p.foreground)
            .child(code_code_touch_kit::sheet_scroll_guard(window, cx))
            .children(self.screens.last().map(|screen| code_code_touch_kit::page_scroll_guard(("screen", screen.view.entity_id()), window, cx)))
            .child(self.edge_swipe(banner_height, cx))
            .child(div().relative().flex_1().min_h_0().w_full()
                .children(self.screens.last().map(Screen::content))
                .children(self.thread_drawer(window, cx))
                .children(banner))
            .children(leaving)
    }
}

/// Android sends the system Back button and gesture as plain Escape.
fn is_back(event: &KeystrokeEvent) -> bool {
    event.keystroke.key == "escape" && !event.keystroke.modifiers.modified()
}

/// The folder the Lead of the machine `session` reaches works in, its home
/// folder, as the chat names folders; `None` when it has none.
fn lead_folder(session: &Session) -> Option<String> {
    session.welcome().home.as_deref().map(|home| home.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests;
