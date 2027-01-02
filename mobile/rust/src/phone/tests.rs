//! The phone on a scripted machine, tapped through as a user would.

mod changes;
mod chat;
mod data;
mod drawer;
mod files;
mod inbox;
mod machines;
mod network;
mod new_threads;
mod notifications;
mod opening;
mod project;
mod scrolling;
mod sending;
mod sheets;
mod test_runs;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use code_code_core::plugin::remote::RemoteProjectInfo;
use code_code_remote_client::calls;
use gpui_kit::component::input::AnyInputState;
use gpui_kit::{Bounds, Corners, KeyDownEvent, KeyUpEvent, ScaledPixels, TextInputAction, TextInputConfiguration, VisualTestContext};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AnyWindowHandle, ElementId, Keystroke, LongPressEvent, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, SharedString, TestAppContext, TouchPhase};
use loft_protocol::{HarnessId, IdeBinding, LOCAL_CHOICE, PermissionMode, REUSE_ORIGINAL, ThreadId, ThreadWorkspace, TurnStatus, WorkIn};

use super::*;
use crate::chats::{ChatKey, Chats};
use crate::machine::Connection;
use crate::profiles::{Place, Profile, new_id};
use crate::scripted::machine::{FINGERPRINT, ScriptedMachine};
use crate::scripted::watcher::{Watcher, ended, last_said, open_request};
use crate::scripted::PROJECT;

/// The time between the scripted agent's steps, short for a test.
const PACE: Duration = Duration::from_millis(20);

/// How long the screen may take to show what the machine did.
const PATIENCE: Duration = Duration::from_secs(20);

/// An image to paste.
const IMAGE: &[u8] = include_bytes!("../../../../crates/agent-chat/chat-ui/assets/brand/antigravity.png");

/// Each tab is named under the project page list.
fn destination(page: &'static str) -> ElementId {
    ElementId::NamedChild(ElementId::from("project-pages").into(), page.into())
}

/// The phone on a scripted machine.
struct Fixture {
    /// The scripted machine's folder (`machine`) and the phone's (`phone`).
    home: tempfile::TempDir,
    runtime: tokio::runtime::Runtime,
    machine: ScriptedMachine,
    profile: Profile,
    /// The window, the phone in GPUI's root as the app opens it.
    window: AnyWindowHandle,
    phone: Entity<Phone>,
}

impl Fixture {
    /// The phone laid out as `layout`, knowing the scripted machine as
    /// `profile`, its host key trusted as `fingerprint`, and where the user
    /// was (`last`); the machine asks for `password` until it knows the phone.
    fn start(cx: &mut TestAppContext, layout: Layout, fingerprint: Option<&str>, password: Option<&str>, last: impl FnOnce(&Profile) -> Option<Place>) -> Self {
        Self::launch(cx, layout, fingerprint, password, last, |_| {})
    }

    /// The trusted machine, on the projects, without the banner over the app bar.
    fn for_navigation(cx: &mut TestAppContext) -> Self {
        let fixture = Self::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
        fixture.dismiss_banner(cx);
        fixture
    }

    /// The scripted agent asks to commit in the background. Dismiss its banner
    /// before testing navigation so it cannot intercept a tap on the app bar.
    fn dismiss_banner(&self, cx: &mut TestAppContext) {
        self.tap("request-dismiss", cx);
        self.wait("request-open", true, cx);
    }

    /// As [`Fixture::start`], `prepare` having its way with the phone's folder
    /// before the app starts.
    fn launch(
        cx: &mut TestAppContext,
        layout: Layout,
        fingerprint: Option<&str>,
        password: Option<&str>,
        last: impl FnOnce(&Profile) -> Option<Place>,
        prepare: impl FnOnce(&std::path::Path),
    ) -> Self {
        cx.executor().allow_parking();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let home = tempfile::tempdir().unwrap();
        let machine = runtime.block_on(ScriptedMachine::start(&home.path().join("machine"), PACE)).unwrap();
        if let Some(password) = password {
            machine.ask_password(password);
        }
        let mut profiles = Profiles::load(&home.path().join("phone")).unwrap();
        let profile = Profile { id: new_id(), name: "Scripted".into(), host: "scripted.lan".into(), port: 22, user: "me".into(), fingerprint: fingerprint.map(str::to_owned) };
        profiles.put(profile.clone()).unwrap();
        profiles.visit(last(&profile)).unwrap();
        prepare(&home.path().join("phone"));
        cx.update(|cx| {
            gpui_kit::init(cx);
            init(runtime.handle().clone(), cx);
            cx.set_global(layout);
        });
        let (window, phone) = Self::open_app(&home, &machine, profiles, &runtime, cx);
        Self { home, runtime, machine, profile, window, phone }
    }

    /// The app on `profiles` and what else the phone keeps, opened.
    fn open_app(home: &tempfile::TempDir, machine: &ScriptedMachine, profiles: Profiles, runtime: &tokio::runtime::Runtime, cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Phone>) {
        let chats = Chats::load(&home.path().join("phone")).unwrap();
        let setup = Setup { profiles, chats, outbox: home.path().join("phone").join("outbox"), dial: Arc::new(machine.clone()), runtime: runtime.handle().clone() };
        let opened = Rc::new(RefCell::new(None));
        let window = cx.add_window({
            let opened = opened.clone();
            move |window, cx| {
                let phone = cx.new(|cx| Phone::new(setup, window, cx));
                *opened.borrow_mut() = Some(phone.clone());
                gpui_kit::base::Root::new(phone, window, cx)
            }
        });
        let phone = opened.borrow_mut().take().expect("the window was built");
        cx.update_window(window.into(), |_, window, _| window.activate_window()).unwrap();
        cx.run_until_parked();
        (window.into(), phone)
    }

    /// Close the app and open it anew on what the phone keeps.
    fn restart(self, cx: &mut TestAppContext) -> Self {
        cx.update_window(self.window, |_, window, _| window.remove_window()).unwrap();
        drop(self.phone);
        // The app that closed lets go of what it kept unsent.
        cx.update(|cx| keep_unsent_in(&self.home.path().join("elsewhere"), cx));
        cx.run_until_parked();
        let profiles = Profiles::load(&self.home.path().join("phone")).unwrap();
        let (window, phone) = Self::open_app(&self.home, &self.machine, profiles, &self.runtime, cx);
        Self { window, phone, ..self }
    }

    /// The scripted machine, trusted, the user last at `place` on it.
    fn at(cx: &mut TestAppContext, layout: Layout, place: impl FnOnce(String) -> Place) -> Self {
        Self::start(cx, layout, Some(FINGERPRINT), None, |profile| Some(place(profile.id.clone())))
    }

    /// Have the phone show what `ask` asks.
    fn ask(&self, ask: Ask, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| self.phone.update(cx, |phone, cx| phone.ask(ask, window, cx))).unwrap();
    }

    /// The id of the element of the machine's that `what` names (`machine-{id}`).
    fn of_machine(&self, what: &str) -> SharedString {
        SharedString::from(what.replace("{id}", &self.profile.id))
    }

    fn keyboard(&self, cx: &mut TestAppContext) -> TextInputConfiguration {
        cx.run_until_parked();
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            match window.focused_input(cx) {
                Some(AnyInputState::Input(input)) => input.read(cx).text_input_configuration(),
                Some(AnyInputState::Textarea(input)) => input.read(cx).text_input_configuration(),
                other => panic!("expected a focused text field, found {other:?}"),
            }
        }).unwrap()
    }

    /// Material exposes its badge to TalkBack as a label under the Changes tab.
    fn has_badge(&self, cx: &mut TestAppContext) -> bool {
        cx.run_until_parked();
        let tree = cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            window.debug_a11y_tree_json().unwrap()
        }).unwrap();
        let tree: serde_json::Value = serde_json::from_str(&tree).unwrap();
        let nodes = tree["nodes"].as_object().unwrap();
        let changes = nodes.values().find(|node| node["aria"]["role"] == "Tab" && node["aria"]["label"] == "Changes").unwrap();
        changes["children"].as_array().is_some_and(|children| children.iter().any(|id| {
            let label = &nodes[id.as_str().unwrap()]["aria"]["label"];
            label.as_str().is_some_and(|text| text == "99+" || text.parse::<usize>().is_ok())
        }))
    }

    fn wait_for_badge(&self, cx: &mut TestAppContext) {
        VisualTestContext::from_window(self.window, cx).simulate_accessibility_activation();
        let deadline = Instant::now() + PATIENCE;
        while !self.has_badge(cx) {
            assert!(Instant::now() < deadline, "Changes has no count");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Type `text` where the keyboard is.
    fn type_text(&self, text: &str, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| window.input(text, cx)).unwrap();
    }

    /// How the phone's connection to the machine is.
    fn connection(&self, cx: &mut TestAppContext) -> Connection {
        self.phone.read_with(cx, |phone, cx| phone.fleet().read(cx).connected(&self.profile.id).unwrap().read(cx).connection().clone())
    }

    /// Whether `id` is on the screen.
    fn shows(&self, id: &ElementId, cx: &mut TestAppContext) -> bool {
        cx.run_until_parked();
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find(id.clone()).is_some()
        })
        .unwrap()
    }

    /// Wait until `id` is on the screen, or isn't when `gone`.
    #[track_caller]
    fn wait(&self, id: impl Into<ElementId>, gone: bool, cx: &mut TestAppContext) {
        let id = id.into();
        let deadline = Instant::now() + PATIENCE;
        while self.shows(&id, cx) == gone {
            assert!(Instant::now() < deadline, "{id:?} didn't {} in time", if gone {
                "go"
            } else {
                "show"
            });
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Finish the Material page entrance before inspecting painted surfaces.
    fn finish_page_entrance(&self, cx: &mut TestAppContext) {
        use gpui_kit_material::motion::{MotionToken, curve};
        let duration = curve(MotionToken::DefaultSpatial).duration().max(curve(MotionToken::DefaultEffects).duration());
        cx.executor().advance_clock(duration);
        cx.run_until_parked();
        cx.update_window(self.window, |_, window, cx| window.render_frame(cx)).unwrap();
    }

    /// The same fixed heading on menus, pickers and their nested pages.
    fn check_sheet_header(&self, name: &str, cx: &mut TestAppContext) {
        use gpui_kit::{px, size};
        self.wait("sheet-title", false, cx);
        cx.executor().advance_clock(Duration::from_millis(200));
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            let sheet = window.find("sheet-content").bounds();
            let handle = window.find("sheet-handle").bounds();
            let badge = window.find("sheet-badge").bounds();
            let title = window.find("sheet-title");
            let subtitle = window.find("sheet-subtitle").bounds();
            assert!(window.within("sheet-content").try_find("close").is_none());
            assert_eq!(title.label(), Some(name));
            assert_eq!(handle.center().x, sheet.center().x);
            assert_eq!(badge.size, size(px(52.), px(52.)));
            assert!(handle.bottom() < badge.top());
            assert_eq!(title.bounds().left() - badge.right(), px(16.));
            assert_eq!(subtitle.left(), title.bounds().left());
            assert!(subtitle.top() >= title.bounds().bottom());
            assert!(subtitle.right() <= sheet.right());
        }).unwrap();
    }

    /// Tap `id`, once it shows. Each of the tap's events comes in an update
    /// of its own, and the screen is drawn after them, as the platform does:
    /// what the tap defers, such as a new field's focus listener, is done
    /// before the next frame.
    #[track_caller]
    fn tap(&self, id: impl Into<ElementId>, cx: &mut TestAppContext) {
        let id = id.into();
        self.wait(id.clone(), false, cx);
        // A bottom sheet starts 100px below its final position. Let the
        // opening animation finish before aiming at one of its rows.
        if cx.update_window(self.window, |_, window, cx| code_code_touch_kit::has_bottom_sheet(window, cx)).unwrap() {
            cx.executor().advance_clock(Duration::from_millis(200));
            cx.run_until_parked();
            cx.update_window(self.window, |_, window, cx| window.render_frame(cx)).unwrap();
        }
        let position = cx.update_window(self.window, |_, window, _| window.find(id).bounds().center()).unwrap();
        for event in tap_events(position) {
            cx.update_window(self.window, |_, window, cx| window.dispatch_event(event, cx)).unwrap();
        }
        cx.update_window(self.window, |_, window, cx| window.render_frame(cx)).unwrap();
    }

    /// Long press `id`, once it shows, the finger on it first.
    fn long_press(&self, id: impl Into<ElementId>, cx: &mut TestAppContext) {
        let id = id.into();
        self.wait(id.clone(), false, cx);
        cx.update_window(self.window, |_, window, cx| {
            window.hover(id.clone(), cx);
            let at = window.find(id).bounds().center();
            for phase in [TouchPhase::Started, TouchPhase::Ended] {
                window.dispatch_event(PlatformInput::LongPress(LongPressEvent { phase, start_position: at, position: at }), cx);
            }
        })
        .unwrap();
        cx.run_until_parked();
    }

    /// Tap what says `label`, a menu's item or a dialog's button.
    fn tap_label(&self, label: &str, cx: &mut TestAppContext) {
        let tapped = cx
            .update_window(self.window, |_, window, cx| {
                window.render_frame(cx);
                window.find_by_label(label).path().last().cloned().unwrap()
            })
            .unwrap();
        self.tap(tapped, cx);
    }

    /// Wait until the phone's connection to the machine is as `expected` says,
    /// which `what` names.
    fn wait_connection(&self, what: &str, expected: impl Fn(&Connection) -> bool, cx: &mut TestAppContext) {
        let deadline = Instant::now() + PATIENCE;
        while !expected(&self.connection(cx)) {
            assert!(Instant::now() < deadline, "the connection wasn't {what} in time");
            std::thread::sleep(Duration::from_millis(10));
            cx.run_until_parked();
        }
    }

    /// Press the system's Back, which Android sends as Escape: whether the app
    /// kept it, rather than letting the system close the app.
    fn back(&self, cx: &mut TestAppContext) -> bool {
        let kept = self.press_back(cx);
        if cx.update_window(self.window, |_, window, cx| code_code_touch_kit::has_bottom_sheet(window, cx)).unwrap() {
            cx.executor().advance_clock(Duration::from_millis(200));
            cx.run_until_parked();
            cx.update_window(self.window, |_, window, cx| window.render_frame(cx)).unwrap();
        }
        kept
    }

    fn press_back(&self, cx: &mut TestAppContext) -> bool {
        let kept = cx.update_window(self.window, |_, window, cx| {
            let keystroke = Keystroke::parse("escape").unwrap();
            let down = KeyDownEvent { keystroke: keystroke.clone(), is_held: false, prefer_character_input: false };
            let result = window.dispatch_event(PlatformInput::KeyDown(down), cx);
            window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
            !result.propagate
        }).unwrap();
        cx.run_until_parked();
        kept
    }

    /// Where the phone keeps that the user is.
    fn last(&self, cx: &mut TestAppContext) -> Option<Place> {
        self.phone.read_with(cx, |phone, cx| phone.fleet().read(cx).profiles().last().cloned())
    }

    /// A thread of `project` made in its own workspace, `text` its draft.
    fn draft_in(&self, project: &RemoteProjectInfo, text: &str) -> ThreadId {
        let binding = IdeBinding {
            project_path: project.path.to_string_lossy().into_owned(),
            project_kind: project.kind.clone(),
            choice: LOCAL_CHOICE.to_owned(),
            provisioning: REUSE_ORIGINAL.to_owned(),
            settings: None,
            label: None,
            files: true,
            request_id: "picked".to_owned(),
            made_as: None,
        };
        let dir = project.dir.to_string_lossy().into_owned();
        self.runtime.block_on(self.machine.host().draft_thread(dir, Some(binding), text)).unwrap()
    }

    fn open_scripted_draft(&self, project: RemoteProjectInfo, text: &str, cx: &mut TestAppContext) {
        let drafted = self.draft_in(&project, text);
        self.ask(Ask::Project { machine: self.profile.id.clone(), project }, cx);
        self.tap(SharedString::from(format!("thread-{drafted}")), cx);
    }

    /// Show `project` with the scripted machine's agent picked for its new threads:
    /// picked in a thread of its own drafted there, as a person picks it in the
    /// model sheet, since the phone's default agent is not on the scripted machine.
    fn open_with_the_scripted_agent(&self, project: RemoteProjectInfo, cx: &mut TestAppContext) {
        self.open_scripted_draft(project, "Later", cx);
        self.tap("model-picker", cx);
        self.tap("sheet-permissions", cx);
        self.tap("sheet-mode-Plan", cx);
        self.wait("sheet-permissions", false, cx);
        assert!(self.back(cx));
        self.wait("sheet-permissions", true, cx);
        self.tap("chat-back", cx);
    }

    /// The threads of the folder `dir`, as the machine's host keeps them.
    fn threads_in(&self, dir: &str) -> Vec<loft_protocol::Thread> {
        self.runtime.block_on(self.machine.host().threads_in(dir.to_owned())).unwrap()
    }

    /// The machine's project named `name`.
    fn the_project_named(&self, name: &str) -> RemoteProjectInfo {
        let watched = self.runtime.block_on(async { self.machine.connect().await.unwrap().0.call(calls::watch_projects()).await.unwrap() });
        watched.into_iter().find(|project| project.name == name).unwrap()
    }

    /// The row of the scripted conversation in its project's list of threads.
    fn conversation(&self) -> SharedString {
        let watcher = self.runtime.block_on(Watcher::of(self.machine.host()));
        SharedString::from(format!("thread-{}", watcher.thread_id()))
    }

    /// Open a project page from the toolbar under the scripted conversation.
    fn open_page(&self, page: &'static str, cx: &mut TestAppContext) {
        self.tap(self.conversation(), cx);
        self.tap(destination(page), cx);
    }

    /// Tap each of `ids` in turn on the screen as it shows now, not drawn
    /// again between the taps, as quick taps land before it changes.
    fn tap_at_once(&self, ids: &[&'static str], cx: &mut TestAppContext) {
        for id in ids {
            self.wait(*id, false, cx);
        }
        cx.update_window(self.window, |_, window, cx| {
            let places: Vec<_> = ids.iter().map(|id| window.find(*id).bounds().center()).collect();
            for event in places.into_iter().flat_map(tap_events) {
                window.dispatch_event(event, cx);
            }
        })
        .unwrap();
        cx.run_until_parked();
    }

    /// Whether a dialog is open.
    fn dialog_open(&self, cx: &mut TestAppContext) -> bool {
        cx.run_until_parked();
        cx.update_window(self.window, |_, window, cx| window.has_active_dialog(cx)).unwrap()
    }

    /// How many screens are on the phone's stack.
    fn screens(&self, cx: &mut TestAppContext) -> usize {
        self.phone.read_with(cx, |phone, _| phone.screens.len())
    }

    /// Wait until the machine answered what the phone asked it so far, as it
    /// answers what is asked through a connection in turn.
    fn settle(&self, cx: &mut TestAppContext) {
        let Connection::Connected { session, .. } = self.connection(cx) else {
            panic!("the phone isn't connected");
        };
        self.runtime.block_on(session.call(calls::list_directory(None))).unwrap();
        cx.run_until_parked();
    }

    /// Wait until `done` holds, the app running meanwhile; `what` says what it waits for.
    fn wait_until(&self, what: &str, done: impl Fn() -> bool, cx: &mut TestAppContext) {
        let deadline = Instant::now() + PATIENCE;
        while !done() {
            assert!(Instant::now() < deadline, "{what} didn't happen in time");
            std::thread::sleep(Duration::from_millis(10));
            cx.run_until_parked();
        }
    }

    fn pinch(&self, id: &'static str, delta: f32, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            let position = window.find(id).bounds().center();
            for (phase, delta) in [(TouchPhase::Started, 0.), (TouchPhase::Moved, delta), (TouchPhase::Ended, 0.)] {
                let event = gpui_kit::PinchEvent { phase, position, delta, modifiers: Modifiers::default() };
                let result = window.dispatch_event(PlatformInput::Pinch(event), cx);
                assert!(!result.propagate, "{id} ignored {phase:?}");
            }
            window.render_frame(cx);
        }).unwrap();
        cx.run_until_parked();
    }

    fn touch(&self, phase: TouchPhase, x: f32, y: f32, cx: &mut TestAppContext) {
        use gpui_kit::{TouchEvent, TouchId, point, px};
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            window.dispatch_event(PlatformInput::Touch(TouchEvent {
                id: TouchId(123),
                phase,
                position: point(px(x), px(y)),
                predicted_position: None,
                force: None,
            }), cx);
        }).unwrap();
        cx.run_until_parked();
    }

    fn pan(&self, x: f32, dx: f32, dy: f32, end: TouchPhase, cx: &mut TestAppContext) {
        for (phase, fraction) in [(TouchPhase::Started, 0.), (TouchPhase::Moved, 0.5), (TouchPhase::Moved, 1.), (end, 1.)] {
            self.touch(phase, x + dx * fraction, 250. + dy * fraction, cx);
            cx.executor().advance_clock(Duration::from_millis(100));
            cx.run_until_parked();
        }
    }

    fn drawer_open(&self, cx: &mut TestAppContext) -> bool {
        self.phone.read_with(cx, |phone, _| phone.drawer.is_open())
    }

    /// A phone with enough threads for a small scroll in either direction.
    fn scrolled_threads(cx: &mut TestAppContext) -> Self {
        use gpui_kit::{px, size};
        let fixture = Fixture::for_navigation(cx);
        cx.simulate_window_resize(fixture.window, size(px(360.), px(480.)));
        let project = fixture.the_project_named(PROJECT);
        for i in 0..10 {
            fixture.runtime.block_on(fixture.machine.host().draft_thread(project.dir.to_string_lossy().into_owned(), None, &format!("Draft {i}"))).unwrap();
        }
        fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project }, cx);
        fixture.wait(fixture.conversation(), false, cx);
        let start = fixture.thread_list_top(cx);
        fixture.pan(180., 0., -48., TouchPhase::Ended, cx);
        assert!(fixture.thread_list_top(cx) < start, "the list must scroll vertically");
        fixture
    }

    fn scroll(&self, phase: TouchPhase, dy: f32, cx: &mut TestAppContext) {
        use gpui_kit::{ScrollDelta, ScrollEvent, ScrollSource, point, px};
        cx.update_window(self.window, |_, window, cx| {
            window.dispatch_event(PlatformInput::Scroll(ScrollEvent {
                position: point(px(180.), px(250.)),
                delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                modifiers: Modifiers::none(),
                touch_phase: phase,
                source: ScrollSource::Touch,
            }), cx);
        }).unwrap();
    }

    fn thread_list_top(&self, cx: &mut TestAppContext) -> Pixels {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            window.find("new-thread").bounds().top()
        }).unwrap()
    }
}

/// The changes show as a tree of their folders or as a list, counted on the
/// bar's Changes and over them, filtered by what their paths hold; a long
/// press reverts a change once confirmed.
// Compare painted corners as well as tap bounds. Material can morph the
// selected surface inside a button without changing its layout.
fn segment_shapes<const N: usize>(window: &gpui_kit::Window, options: [(&'static str, &'static str); N]) -> [(Bounds<ScaledPixels>, Corners<ScaledPixels>); N] {
    let quads = window.painted_quads();
    options.map(|(id, label)| {
        let button = window.find(id);
        assert_eq!(button.label(), Some(label));
        let bounds = button.bounds().scale(window.scale_factor());
        let surface = quads.iter().find(|q| q.bounds == bounds && q.corner_radii.top_left.0 > 0.).expect("rounded segment");
        (bounds, surface.corner_radii)
    })
}

/// Open on the scripted machine, in its folder `web`, a Node.js package that
/// shows one project file, its solution `Web.sln`.
fn browse_web(fixture: &Fixture, cx: &mut TestAppContext) {
    fixture.tap(fixture.of_machine("open-on-{id}"), cx);
    // The home folder holds api, notes and web, folders in that order.
    fixture.tap("entry-2", cx);
    fixture.wait("entry-2", true, cx);
    fixture.wait("open-folder", false, cx);
}

/// The events of a finger tapping at `position`: it comes over it, presses and lifts.
fn tap_events(position: Point<Pixels>) -> [PlatformInput; 3] {
    [
        PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: None, modifiers: Modifiers::default() }),
        PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position, modifiers: Modifiers::default(), click_count: 1, first_mouse: false }),
        PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position, modifiers: Modifiers::default(), click_count: 1 }),
    ]
}

/// Start a draft in a repository with an existing worktree on another branch.
fn new_git_draft(fixture: &Fixture, cx: &mut TestAppContext) -> (String, std::path::PathBuf) {
    let api = fixture.the_project_named(PROJECT);
    let other = fixture.home.path().join("api-other");
    git(&api.dir, &["init", "-q", "-b", "main"]);
    git(&api.dir, &["-c", "user.name=Phone", "-c", "user.email=phone@example.com", "commit", "-q", "--allow-empty", "-m", "Start"]);
    git(&api.dir, &["worktree", "add", "-q", "-b", "other", &other.to_string_lossy()]);
    git(&api.dir, &["branch", "feature"]);
    let dir = api.dir.to_string_lossy().into_owned();
    fixture.open_with_the_scripted_agent(api, cx);
    fixture.tap("new-thread", cx);
    let pinned = || fixture.threads_in(&dir).into_iter().find(|thread| thread.checkout_origin.is_some());
    fixture.wait_until("the thread made", || pinned().is_some(), cx);
    (dir, other)
}

/// Run Git with `args` in `dir`.
fn git(dir: &std::path::Path, args: &[&str]) {
    let status = std::process::Command::new("git").arg("-C").arg(dir).args(args).status().unwrap();
    assert!(status.success(), "git {args:?} failed");
}
