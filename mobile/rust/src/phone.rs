//! The phone's screens, one above the other: the machines with their
//! projects, as the desktop's Projects panel shows them; a machine's own
//! screen, a folder of it to open, a project (its chat, explorer,
//! changes and run), a Lead's chat, a file. Back returns to the one below; going back never closes
//! anything on the machine. On the first screen, Back pressed twice closes the
//! app, the first time saying so.

mod agents;
mod browse;
mod closing;
mod colors;
mod create;
mod drawer;
mod file;
mod form_fields;
mod home;
mod image;
mod inbox;
mod link;
mod added_machine_form;
mod machine;
mod machine_form;
mod navigation;
mod network;
mod notifications;
mod ntfy;
mod project;
mod project_picker;
mod requests;
mod subagent;
mod terminal;
mod test;
mod test_output;
mod thread_form;
mod ui;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_chat_ui::host::Runtime;
use agent_chat_ui::image_preview::GalleryPage;
use agent_chat_ui::layout::Layout;
use agent_chat_ui::outbox::keep_unsent_in;
use agent_chat_ui::windows;
use gpui_kit::base::actions::Cancel;
use gpui_kit::component::{Theme, ThemeMode, WindowExt as _};
use gpui_kit::{App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement, KeystrokeEvent, ParentElement as _, Render, Styled as _, Subscription, Task, Window, div};
use loft_protocol::ThreadId;

use self::agents::AgentWatch;
use self::colors::Palette;
use self::navigation::{Ask, PhoneScreen, Screen};
use self::requests::Requests;
pub use self::ntfy::CanOpen;
use crate::chats::Chats;
use crate::fleet::Fleet;
use crate::fonts;
use crate::machine::Dial;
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

/// What the phone needs from its platform.
pub struct Setup {
    pub profiles: Profiles,
    /// What it keeps of its chats: their active threads, the thread each shows.
    pub chats: Chats,
    /// The folder where it keeps the messages not sent yet.
    pub outbox: PathBuf,
    /// How it reaches machines: over SSH, as this device.
    pub dial: Arc<dyn Dial>,
    /// Where the work with the machines runs.
    pub runtime: Runtime,
}

/// What fills the phone's screen.
pub struct Phone {
    fleet: Entity<Fleet>,
    /// How the threads stand on the machines online, for the drawer and the notices.
    agents: Entity<AgentWatch>,
    drawer: drawer::Drawer,
    /// What waits for the user on them, for the banner and the inbox.
    requests: Entity<Requests>,
    notice_timer: Option<(gpui_kit::SharedString, Task<()>)>,
    /// The thread a link is to open, until its machine says it has it.
    linked: Option<ThreadId>,
    /// The screens, the one shown last.
    screens: Vec<Screen>,
    /// The chats left for a thread of another chat, kept with the drafts in them.
    left: Vec<Screen>,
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

impl Phone {
    /// The phone on the machines of `setup`, connecting to them all, back
    /// where the user was last.
    pub fn new(setup: Setup, window: &mut Window, cx: &mut Context<Self>) -> Self {
        keep_unsent_in(&setup.outbox, cx);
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
                let menu = code_code_touch_kit::set_bottom_sheet_aside(window, cx);
                let screen = cx.new(|cx| image::GalleryScreen::new(gallery, menu, cx));
                phone.push_here(screen, window, cx);
            });
        })));
        let agents = cx.new(|cx| AgentWatch::new(fleet.clone(), cx));
        cx.observe_in(&agents, window, |phone, _, window, cx| {
            phone.refresh_thread_switch(cx);
            phone.open_linked(window, cx);
        }).detach();
        let requests = cx.new(|cx| Requests::new(fleet.clone(), agents.clone(), cx));
        cx.observe(&requests, |_, _, cx| cx.notify()).detach();
        let home = cx.new(|cx| home::HomeScreen::new(fleet.clone(), agents.clone(), requests.clone(), None, cx));
        let mut phone = Self {
            fleet,
            agents,
            drawer: drawer::Drawer::default(),
            requests,
            notice_timer: None,
            linked: None,
            screens: Vec::new(),
            left: Vec::new(),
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
            self.ask(Ask::Back, window, cx);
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
}

impl Render for Phone {
    /// The screen shown, clear of what the system covers: the status bar, the
    /// notch, the home indicator and the keyboard.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        // What the system covers continues the page of the screen shown.
        let page = match self.place() {
            Some(Place::Lead { machine, .. }) => agent_chat_ui::theme::Palette::of(cx).tinted(self.fleet.read(cx).lead_of(&machine, cx)).page,
            _ => p.background,
        };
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
            .bg(page)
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

#[cfg(test)]
mod tests;
