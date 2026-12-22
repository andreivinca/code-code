//! The phone on a scripted machine, tapped through as a user would.

mod files;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use code_code_core::kept_chats::ChatOwner;
use code_code_remote_client::calls;
use gpui_kit::component::input::AnyInputState;
use gpui_kit::{Bounds, Corners, KeyDownEvent, KeyUpEvent, ScaledPixels, TextInputAction, TextInputConfiguration, VisualTestContext};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AnyWindowHandle, ElementId, Keystroke, LongPressEvent, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, SharedString, TestAppContext, TouchPhase};
use loft_protocol::{HarnessId, IdeBinding, LOCAL_CHOICE, PermissionMode, REUSE_ORIGINAL, ThreadWorkspace, TurnStatus, WorkIn};

use super::*;
use crate::chats::Chats;
use crate::machine::Connection;
use crate::profiles::{Profile, new_id};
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

    /// The scripted agent asks to commit in the background. Dismiss its banner
    /// before testing navigation so it cannot intercept a tap on the app bar.
    fn for_navigation(cx: &mut TestAppContext) -> Self {
        let fixture = Self::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
        fixture.tap("request-dismiss", cx);
        fixture.wait("request-open", true, cx);
        fixture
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
        let chats = Chats::load(&home.path().join("phone")).unwrap();
        let setup = Setup { profiles, chats, dial: Arc::new(machine.clone()), runtime: runtime.handle().clone() };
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
        Self { home, runtime, machine, profile, window: window.into(), phone }
    }

    /// The scripted machine, trusted, the user last at `place` on it.
    fn at(cx: &mut TestAppContext, layout: Layout, place: impl FnOnce(String) -> Place) -> Self {
        Self::start(cx, layout, Some(FINGERPRINT), None, |profile| Some(place(profile.id.clone())))
    }

    /// Have the phone show what `ask` asks.
    fn ask(&self, ask: Ask, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| self.phone.update(cx, |phone, cx| phone.ask(&ask, window, cx))).unwrap();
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

    fn open_scripted_draft(&self, project: RemoteProjectInfo, text: &str, cx: &mut TestAppContext) {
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
        let drafted = self.runtime.block_on(self.machine.host().draft_thread(dir, Some(binding), text)).unwrap();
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
}

#[gpui_kit::test]
fn without_machines_the_home_offers_to_add_one(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let home = tempfile::tempdir().unwrap();
    let machine = runtime.block_on(ScriptedMachine::start(&home.path().join("machine"), PACE)).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        init(runtime.handle().clone(), cx);
    });
    let profiles = Profiles::load(&home.path().join("phone")).unwrap();
    let chats = Chats::load(&home.path().join("phone")).unwrap();
    let setup = Setup { profiles, chats, dial: Arc::new(machine), runtime: runtime.handle().clone() };
    let phone = cx.add_window(|window, cx| Phone::new(setup, window, cx));
    cx.run_until_parked();
    cx.update_window(phone.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("add-first-machine").is_some(), "adding a machine isn't offered");
        assert!(window.try_find("back").is_none(), "there is nothing to go back to");
        window.click("add-machine", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(phone.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("add").is_some(), "the form isn't shown");
    })
    .unwrap();
}

/// A project opens on its chat's list of threads, without the bar of its
/// other pages, and its pages and files open no chat of their own.
#[gpui_kit::test]
fn a_project_opens_on_its_chat_s_threads_without_the_bar(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    fixture.wait(fixture.of_machine("{id}-project-0"), false, cx);
    fixture.wait_until("the home agent watch", || fixture.machine.calls("OpenChat") > 0, cx);
    let at_home = fixture.machine.calls("OpenChat");
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.wait("chat-back", false, cx);
    assert!(!fixture.shows(&destination("explorer"), cx), "the chat's list of threads shows the bar");
    fixture.wait_until("the project chat", || fixture.machine.calls("OpenChat") > at_home, cx);
    fixture.open_page("explorer", cx);
    fixture.tap("explorer-src", cx);
    fixture.tap("explorer-session.rs", cx);
    fixture.wait("file-lines", false, cx);
    fixture.settle(cx);
    assert_eq!(fixture.machine.calls("OpenChat"), at_home + 1);
}

#[gpui_kit::test]
fn the_project_page_rises_without_moving_the_toolbar(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.open_page("explorer", cx);
    fixture.wait("back", false, cx);
    let positions = |cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, _| {
        (window.find("back").bounds().top(), window.find(destination("explorer")).bounds())
    }).unwrap();
    let (start, toolbar) = positions(cx);
    fixture.finish_page_entrance(cx);
    let (end, settled_toolbar) = positions(cx);
    assert!(end < start);
    assert_eq!(toolbar, settled_toolbar);
}

/// Back, the system's or the header's, goes up to the folder above in the Explorer.
#[gpui_kit::test]
fn the_system_s_back_goes_up_the_explorer_as_its_header_s_does(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.open_page("explorer", cx);
    fixture.tap("explorer-src", cx);
    fixture.wait("explorer-session.rs", false, cx);
    fixture.tap("back", cx);
    fixture.wait("explorer-src", false, cx);
    fixture.tap("explorer-src", cx);
    fixture.wait("explorer-session.rs", false, cx);
    assert!(fixture.back(cx));
    fixture.wait("explorer-session.rs", true, cx);
    assert!(
        fixture.shows(&"explorer-src".into(), cx),
        "system Back skipped the parent folder, project chat visible = {}",
        fixture.shows(&"chat-back".into(), cx),
    );
}

/// A project's chat is made once, as the project's screen is: another page
/// and the chat's button show the same thread again, its draft kept; Back from
/// a thread shows the list of threads, and from there leaves the project,
/// which closes the chat there.
#[gpui_kit::test]
fn a_project_s_chat_lives_as_long_as_its_screen(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.wait_until("the home agent watch", || fixture.machine.calls("OpenChat") > 0, cx);
    let at_home = fixture.machine.calls("OpenChat");
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.wait_until("the project chat", || fixture.machine.calls("OpenChat") == at_home + 1, cx);
    let thread = SharedString::from(format!("thread-{}", watcher.thread_id()));
    fixture.tap(thread.clone(), cx);
    fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some()));
    fixture.wait("stop", false, cx);
    fixture.tap("input-state", cx);
    fixture.type_text("Then push it", cx);
    fixture.wait("stop", true, cx);
    fixture.tap(destination("explorer"), cx);
    fixture.tap(destination("chat"), cx);
    fixture.wait("send", false, cx);
    assert!(!fixture.shows(&"stop".into(), cx), "the draft was lost");
    fixture.settle(cx);
    assert_eq!(fixture.machine.calls("OpenChat"), at_home + 1, "the chat was opened again");
    let closed = fixture.machine.calls("CloseChat");
    fixture.tap("chat-back", cx);
    fixture.wait(thread, false, cx);
    // Leaving the thread reveals its pending approval over the app bar.
    fixture.tap("request-dismiss", cx);
    fixture.tap("chat-back", cx);
    fixture.wait("chat-back", true, cx);
    fixture.wait_until("the chat closed there", || fixture.machine.calls("CloseChat") > closed, cx);
}

/// Back while a dialog is open closes the dialog, and only it.
#[gpui_kit::test]
fn back_closes_a_dialog_and_stays_on_its_page(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.open_page("changes", cx);
    fixture.long_press("change-0", cx);
    fixture.tap_label("Revert", cx);
    assert!(fixture.dialog_open(cx));
    assert!(fixture.back(cx));
    assert!(!fixture.dialog_open(cx), "Back left the dialog open");
    assert!(fixture.shows(&"change-0".into(), cx), "Back left the page too");
    assert!(fixture.back(cx));
    fixture.wait("chat-back", false, cx);
    assert_eq!(fixture.machine.calls("revert_git_changes"), 0);
}

/// Back while a folder of the Explorer is on its way leaves the page and
/// drops the listing: the Explorer shows where it was when it shows again.
#[gpui_kit::test]
fn back_while_a_folder_lists_leaves_it_unlisted(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.open_page("explorer", cx);
    fixture.wait("explorer-src", false, cx);
    let gate = fixture.machine.hold_next("list_files");
    fixture.tap("explorer-src", cx);
    assert!(fixture.back(cx));
    fixture.wait("chat-back", false, cx);
    gate.notify_one();
    fixture.settle(cx);
    fixture.tap(destination("explorer"), cx);
    fixture.wait("explorer-src", false, cx);
    assert!(!fixture.shows(&"explorer-session.rs".into(), cx), "the dropped listing showed");
}

#[gpui_kit::test]
fn projects_keeps_the_machine_actions_separate_from_expanding_the_list(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};

    let fixture = Fixture::for_navigation(cx);
    let band = fixture.of_machine("machine-{id}");
    let project = fixture.of_machine("{id}-project-0");
    let lead = fixture.of_machine("lead-of-{id}");
    let open = fixture.of_machine("open-on-{id}");
    fixture.wait(project.clone(), false, cx);
    for width in [320., 360.] {
        cx.simulate_window_resize(fixture.window, size(px(width), px(780.)));
        cx.run_until_parked();
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            let machine = window.find(band.clone()).bounds();
            let row = window.find(project.clone()).bounds();
            let lead = window.find(lead.clone()).bounds();
            let open = window.find(open.clone()).bounds();
            let add = window.find("add-machine").bounds();
            assert_eq!(machine.size, size(px(width - 32.), px(60.)));
            assert_eq!(row.size.height, px(56.));
            assert!(row.left() > machine.left() && row.top() > machine.bottom());
            assert!(add.bottom() <= machine.top());
            assert!(lead.right() <= open.left() && open.right() <= machine.right());
            for action in [lead, open, add] {
                assert!(action.size.width >= px(44.) && action.size.height >= px(44.), "{action:?}");
            }
        }).unwrap();
    }
    fixture.tap(band.clone(), cx);
    assert!(!fixture.shows(&project.clone().into(), cx));
    fixture.tap(lead, cx);
    fixture.tap("chat-back", cx);
    assert!(!fixture.shows(&project.clone().into(), cx));
    fixture.tap(open, cx);
    fixture.wait("entry-2", false, cx);
    fixture.tap("back", cx);
    fixture.wait(band.clone(), false, cx);
    assert!(!fixture.shows(&project.clone().into(), cx));
    fixture.tap(band, cx);
    fixture.wait(project, false, cx);
}

#[gpui_kit::test]
fn the_first_connection_trusts_the_machine_and_the_home_shows_its_projects(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, None, None, |_| None);
    fixture.wait(fixture.of_machine("{id}-project-0"), false, cx);
    let trusted = fixture.phone.read_with(cx, |phone, cx| phone.fleet().read(cx).profiles().machine(&fixture.profile.id).unwrap().fingerprint.clone());
    assert_eq!(trusted.as_deref(), Some(FINGERPRINT));
    fixture.tap(fixture.of_machine("lead-of-{id}"), cx);
    fixture.tap("chat-back", cx);
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.wait("chat-back", false, cx);
}

#[gpui_kit::test]
fn a_project_shows_the_dots_of_its_threads_and_a_dot_opens_its_thread(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    let request = fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some())).clone();
    let thread = watcher.thread_id().clone();
    fixture.wait(fixture.of_machine("{id}-project-0"), false, cx);
    let Connection::Connected { projects, .. } = fixture.connection(cx) else {
        panic!("the machine isn't connected");
    };
    let ix = projects.iter().position(|project| project.name == PROJECT).unwrap();
    let dot = fixture.of_machine(&format!("{{id}}-project-{ix}-thread-{}", thread.0));

    fixture.tap("request-dismiss", cx);
    fixture.tap(dot.clone(), cx);
    fixture.wait(SharedString::from(format!("{}-AllowOnce", open_request(&request).unwrap())), false, cx);
    let dir = projects[ix].dir.to_string_lossy().into_owned();
    let owner = ChatOwner::Project(projects[ix].path.clone());
    let shown = fixture.phone.read_with(cx, |phone, cx| phone.fleet().read(cx).chats().borrow().shown(&fixture.profile.id, &dir, &owner));
    assert_eq!(shown, Some(thread));
    fixture.tap("chat-back", cx);
    fixture.tap("chat-back", cx);
    fixture.wait(dot, false, cx);
}

#[gpui_kit::test]
fn a_long_press_on_a_machine_offers_to_remove_it(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    fixture.wait(fixture.of_machine("{id}-project-0"), false, cx);
    fixture.long_press(fixture.of_machine("machine-{id}"), cx);
    assert!(fixture.shows(&"sheet-content".into(), cx));
    fixture.check_sheet_header("Machine", cx);
    fixture.tap_label("Remove Scripted", cx);
    fixture.wait("add-first-machine", false, cx);
    assert!(fixture.phone.read_with(cx, |phone, cx| phone.fleet().read(cx).profiles().machines().is_empty()));
}

#[gpui_kit::test]
fn back_returns_to_the_projects_where_pressed_twice_it_closes_the_app(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.wait("chat-back", false, cx);
    assert!(fixture.back(cx), "Back closed the app from a project");
    fixture.wait(fixture.of_machine("machine-{id}"), false, cx);
    assert!(!fixture.shows(&"leaving".into(), cx), "coming back to the projects said the app closes");
    fixture.tap("add-machine", cx);
    fixture.wait("add", false, cx);
    let phone_keys = fixture.phone.read_with(cx, |phone, _| phone.focus.clone());
    let field_keys = cx.update_window(fixture.window, |_, window, cx| {
        window.focus_next(cx);
        window.focused(cx)
    });
    assert!(field_keys.unwrap().is_some_and(|keys| keys != phone_keys), "no field of the form took the keys");
    assert!(fixture.back(cx), "Back closed the app from the form, its field holding the keys");
    fixture.wait("add", true, cx);

    assert!(fixture.back(cx), "the first Back on the projects closed the app");
    fixture.wait("leaving", false, cx);
    cx.executor().advance_clock(LEAVING);
    fixture.wait("leaving", true, cx);

    assert!(fixture.back(cx), "a Back after the toast went closed the app");
    fixture.wait("leaving", false, cx);
    assert!(!fixture.back(cx), "the second Back didn't close the app");
    fixture.wait("leaving", true, cx);
}

#[gpui_kit::test]
fn a_machine_that_does_not_know_the_phone_asks_for_the_password_once(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), Some("secret"), |_| None);
    fixture.tap(fixture.of_machine("machine-{id}"), cx);
    fixture.wait("sign-in", false, cx);
    let keyboard = fixture.keyboard(cx);
    assert_eq!(keyboard.input_action, TextInputAction::Go);
    assert!(!keyboard.suggestions && !keyboard.autocorrect);
    fixture.type_text("wrong", cx);
    fixture.tap("sign-in", cx);
    fixture.wait_connection("refused", |connection| matches!(connection, Connection::PasswordNeeded { refused: true }), cx);
    fixture.type_text("secret", cx);
    fixture.tap("sign-in", cx);
    fixture.wait(fixture.of_machine("{id}-project-0"), false, cx);
    assert!(!fixture.shows(&"back".into(), cx), "the machine's screen stayed once it was online");
}

#[gpui_kit::test]
fn a_changed_host_key_is_refused_until_trusted_again(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some("SHA256:before"), None, |profile| Some(Place::Machine { machine: profile.id.clone() }));
    fixture.wait("trust", false, cx);
    assert!(!fixture.shows(&fixture.of_machine("{id}-project-0").into(), cx), "the projects showed through a changed key");
    fixture.tap("trust", cx);
    fixture.wait(fixture.of_machine("{id}-project-0"), false, cx);
}

#[gpui_kit::test]
fn the_phone_answers_the_approval_in_a_project_chat(cx: &mut TestAppContext) {
    answer_the_approval(Layout::Phone, cx);
}

#[gpui_kit::test]
fn the_desktop_layout_answers_the_same_approval(cx: &mut TestAppContext) {
    answer_the_approval(Layout::Desktop, cx);
}

/// The scripted conversation, opened from its project's threads, in a chat
/// laid out as `layout`: its approval shows, a tap on Allow once reaches the
/// machine's host, and the turn ends committed.
fn answer_the_approval(layout: Layout, cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, layout, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    if layout.is_phone() {
        fixture.tap(SharedString::from(format!("thread-{}", watcher.thread_id())), cx);
    } else {
        fixture.tap("header-active-threads", cx);
        fixture.tap(SharedString::from(format!("active-{}", watcher.thread_id())), cx);
    }

    let request = fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some())).clone();
    let allow = SharedString::from(format!("{}-AllowOnce", open_request(&request).unwrap()));
    fixture.tap(allow.clone(), cx);
    let done = fixture.runtime.block_on(watcher.until(ended));
    assert_eq!(done.turns.last().map(|turn| turn.status), Some(TurnStatus::Completed));
    assert!(last_said(done).starts_with("Committed as"));
    fixture.wait(allow, true, cx);
}

#[gpui_kit::test]
fn a_published_artifact_opens_from_the_bottom_sheet(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.runtime.block_on(watcher.decide(loft_protocol::DecisionKind::Deny));
    fixture.runtime.block_on(watcher.send("Publish a test artifact"));
    fixture.runtime.block_on(watcher.until(|model| ended(model) && model.items.iter().any(|item| {
        matches!(&item.body, loft_protocol::ItemBody::ToolCall { tool, .. } if tool.ends_with("publish_artifact"))
    })));
    let project = fixture.the_project_named(PROJECT);
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project }, cx);
    fixture.tap(fixture.conversation(), cx);
    fixture.tap("thread-work", cx);
    fixture.wait("sheet-content", false, cx);
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        let sheet = window.find("sheet-content").bounds();
        assert!(window.try_find("work-empty").is_none());
        let artifact = window.find_by_label("Session report").bounds();
        assert_eq!(sheet.bottom(), window.viewport_size().height);
        assert!(artifact.top() >= sheet.top() && artifact.bottom() <= sheet.bottom());
        assert!(artifact.size.height >= gpui_kit::px(44.));
    }).unwrap();
    fixture.tap_label("Session report", cx);
    fixture.wait("sheet-content", true, cx);
    let deadline = Instant::now() + PATIENCE;
    while cx.opened_url().is_none() {
        assert!(Instant::now() < deadline, "the artifact did not open");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(cx.opened_url().unwrap().starts_with("http://127.0.0.1:"));
    assert_eq!(fixture.machine.calls("get_artifact"), 1);
}

/// Only Artifacts stays beside the thread controls. Project tools sit below the composer.
#[gpui_kit::test]
fn the_empty_artifacts_menu_omits_project_tools(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    cx.simulate_window_resize(fixture.window, size(px(360.), px(780.)));
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.tap(fixture.conversation(), cx);
    fixture.wait("thread-work", false, cx);
    for width in [320., 412., 360.] {
        cx.simulate_window_resize(fixture.window, size(px(width), px(780.)));
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            let new_thread = window.find("new-thread-button").bounds();
            let artifacts = window.find("thread-work").bounds();
            assert!(artifacts.size.height >= code_code_touch_kit::TOUCH_TARGET);
            assert_eq!(artifacts.center().y, new_thread.center().y);
            assert!(artifacts.left() > new_thread.right() && artifacts.right() <= px(width));
            for old in ["chat-explorer", "chat-changes", "chat-run", "page-chat"] {
                assert!(window.try_find(old).is_none());
            }
            assert!(window.try_find(destination("home")).is_none());
            let composer = window.find("model-picker").bounds();
            let bar = Bounds::new(gpui_kit::point(px(0.), window.viewport_size().height - px(72.)), size(px(width), px(72.)));
            let background = agent_chat_ui::theme::Palette::of(cx).background;
            assert!(window.painted_quads().iter().any(|q| {
                q.bounds == bar.scale(window.scale_factor()) && q.background == background.into()
            }), "the toolbar should continue the chat background across the screen");
            let mut edge = px(0.);
            for page in ["explorer", "changes", "run", "chat"] {
                let button = window.find(destination(page)).bounds();
                assert!(button.top() > composer.bottom() && button.top() > bar.top() && button.bottom() < bar.bottom());
                assert!(button.size.width >= px(44.));
                assert_eq!(button.size.height, px(47.));
                assert!(button.left() >= edge && button.right() <= px(width));
                edge = button.right();
            }
        }).unwrap();
    }
    fixture.tap("thread-work", cx);
    fixture.wait("sheet-title", false, cx);
    assert!(fixture.shows(&"sheet-content".into(), cx));
    for page in ["work-explorer", "work-search", "work-changed-files", "work-run"] {
        assert!(!fixture.shows(&page.into(), cx), "the menu repeats {page}");
    }
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        let sheet = window.find("sheet-content").bounds();
        let handle = window.find("sheet-handle").bounds();
        assert_eq!(handle.center().x, sheet.center().x);
        assert_eq!(handle.top() - sheet.top(), px(16.));
        let title = window.find("sheet-title");
        assert_eq!(title.label(), Some("Artifacts"));
        assert!(window.try_find("sheet-subtitle").is_none());
        let empty = window.find("work-empty").bounds();
        assert!(title.bounds().top() > handle.bottom() && title.bounds().bottom() < empty.top());
        assert!(empty.bottom() <= sheet.bottom());
    }).unwrap();
    assert!(fixture.back(cx));
    fixture.wait("sheet-content", true, cx);
    fixture.tap(destination("changes"), cx);
    fixture.wait("changes-count", false, cx);
    fixture.wait_for_badge(cx);
}

#[gpui_kit::test]
fn fork_uses_the_shared_sheet_and_back_keeps_the_conversation(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    let done = fixture.runtime.block_on(watcher.decide(loft_protocol::DecisionKind::Deny));
    let turn = &done.turns.last().unwrap().id;
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.tap(fixture.conversation(), cx);
    fixture.tap(SharedString::from(format!("fork-turn-{turn}")), cx);
    fixture.check_sheet_header("Fork from here", cx);
    assert!(fixture.back(cx));
    fixture.wait("sheet-content", true, cx);
    assert!(fixture.shows(&"model-picker".into(), cx));
}

/// An image the keyboard pastes from its own clipboard, as Android's keyboards offer
/// one, is attached to the message being written in the chat.
#[gpui_kit::test]
fn an_image_the_keyboard_pastes_is_attached_to_the_message(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.tap(SharedString::from(format!("thread-{}", watcher.thread_id())), cx);
    let request = fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some())).clone();
    fixture.wait(SharedString::from(format!("{}-AllowOnce", open_request(&request).unwrap())), false, cx);
    assert!(!fixture.shows(&ElementId::from(SharedString::from("attachment-x-0")), cx));
    fixture.tap("input-state", cx);

    let image = gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Png, IMAGE.to_vec());
    let paste = agent_chat_ui::chat::PasteContent(gpui_kit::ClipboardItem::new_image(&image));
    cx.update_window(fixture.window, |_, window, cx| window.dispatch_action(Box::new(paste), cx)).unwrap();
    fixture.wait("attachment-x-0", false, cx);
}

#[gpui_kit::test]
fn the_phone_composer_grows_above_a_single_row_of_controls(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: fixture.the_project_named(PROJECT) }, cx);
    fixture.tap(fixture.conversation(), cx);
    fixture.wait("model-picker", false, cx);
    fixture.finish_page_entrance(cx);
    let measure = |cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        let card = window.find("composer-card").bounds();
        let attach = window.find("attach").bounds();
        let model = window.find("model-picker").bounds();
        let action = window.try_find("stop").unwrap_or_else(|| window.find("send")).bounds();
        let input = window.find("input-state").bounds();
        let painted = card.scale(window.scale_factor());
        assert!(window.painted_quads().iter().any(|q| q.bounds == painted && q.corner_radii.top_left.0 > 0.));
        assert!(card.left() > px(0.) && card.right() < window.viewport_size().width);
        assert!(input.top() >= card.top() && input.bottom() <= model.top());
        assert!(attach.left() > card.left() && action.right() < card.right());
        assert!(attach.right() < model.left() && model.right() < action.left());
        assert_eq!(attach.center().y, action.center().y);
        assert_eq!(model.center().y, action.center().y);
        card.size.height
    }).unwrap();
    for width in [320., 412., 360.] {
        cx.simulate_window_resize(fixture.window, size(px(width), px(780.)));
        assert!(measure(cx) <= px(116.));
    }
    let empty = measure(cx);
    fixture.tap("input-state", cx);
    fixture.type_text("One\nTwo\nThree", cx);
    cx.run_until_parked();
    assert!(measure(cx) > empty);
}

/// An image pasted with nothing typed is a message: send takes it to the
/// machine, where it waits for the agent's turn to end.
#[gpui_kit::test]
fn an_image_pasted_alone_is_sent(cx: &mut TestAppContext) {
    let (fixture, mut watcher) = paste_an_image_alone(cx);
    fixture.tap("send", cx);
    let model = fixture.runtime.block_on(watcher.until(|model| !model.queue.is_empty()));
    assert_eq!(model.queue[0].attachments.len(), 1);
    assert!(!fixture.shows(&ElementId::from(SharedString::from("attachment-x-0")), cx), "the image stayed in the composer");
}

#[gpui_kit::test]
fn back_closes_the_chat_gallery_after_browsing_images(cx: &mut TestAppContext) {
    use agent_chat_ui::image_preview::{Pic, open_gallery};

    let fixture = Fixture::for_navigation(cx);
    let screens = fixture.screens(cx);
    let pics = ["one.png", "two.png"].map(|name| Pic::Loaded {
        image: std::sync::Arc::new(gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Png, IMAGE.to_vec())),
        name: name.into(),
    });
    cx.update_window(fixture.window, |_, window, cx| open_gallery(pics.into(), 0, window, cx)).unwrap();
    fixture.finish_page_entrance(cx);
    assert!(!fixture.dialog_open(cx));
    assert_eq!(fixture.screens(cx), screens + 1);
    cx.update_window(fixture.window, |_, window, _| {
        for id in ["back", "gallery-less", "gallery-fit", "gallery-more", "image-actions"] {
            let size = window.find(id).bounds().size;
            assert!(size.width >= gpui_kit::px(48.) && size.height >= gpui_kit::px(48.), "{id}: {size:?}");
        }
    }).unwrap();
    let width = |cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        window.find("gallery-picture").bounds().size.width
    }).unwrap();
    let fit = width(cx);
    fixture.pinch("gallery-stage", 1., cx);
    assert!(width(cx) > fit);
    fixture.tap("gallery-fit", cx);
    assert_eq!(width(cx), fit);
    fixture.tap("gallery-more", cx);
    fixture.tap("gallery-fit", cx);
    fixture.tap("gallery-next", cx);
    fixture.tap("image-actions", cx);
    fixture.check_sheet_header("Image", cx);
    assert!(fixture.back(cx));
    assert_eq!(fixture.screens(cx), screens + 1);
    assert!(fixture.back(cx));
    assert!(!fixture.dialog_open(cx));
    assert_eq!(fixture.screens(cx), screens);
}

/// An image sent alone that doesn't reach the machine goes back into the
/// composer, as a message's text does.
#[gpui_kit::test]
fn an_image_sent_alone_while_the_machine_is_gone_stays_in_the_composer(cx: &mut TestAppContext) {
    let (fixture, _watcher) = paste_an_image_alone(cx);
    fixture.machine.hang_up();
    fixture.wait_connection("unreachable", |connection| matches!(connection, Connection::Unreachable { .. }), cx);
    fixture.tap("send", cx);
    fixture.wait("attachment-x-0", false, cx);
}

/// Open the conversation, its agent waiting for an approval, and paste an
/// image into its empty composer.
fn paste_an_image_alone(cx: &mut TestAppContext) -> (Fixture, Watcher) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.tap(SharedString::from(format!("thread-{}", watcher.thread_id())), cx);
    fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some()));
    fixture.wait("stop", false, cx);
    fixture.tap("input-state", cx);
    let image = gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Png, IMAGE.to_vec());
    let paste = agent_chat_ui::chat::PasteContent(gpui_kit::ClipboardItem::new_image(&image));
    cx.update_window(fixture.window, |_, window, cx| window.dispatch_action(Box::new(paste), cx)).unwrap();
    fixture.wait("send", false, cx);
    (fixture, watcher)
}

/// While the agent works the composer's button stops it, and once a message
/// is typed it sends it to the queue: a phone's Enter only breaks the line.
#[gpui_kit::test]
fn typing_while_the_agent_works_turns_stop_into_send(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.tap(SharedString::from(format!("thread-{}", watcher.thread_id())), cx);
    fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some()));
    fixture.wait("stop", false, cx);
    fixture.tap("input-state", cx);
    fixture.type_text("Then push it", cx);
    fixture.wait("stop", true, cx);
    fixture.tap("send", cx);
    fixture.wait("stop", false, cx);
    assert!(!fixture.shows(&"send".into(), cx), "the emptied composer still offers to send");
}

#[gpui_kit::test]
fn a_new_thread_uses_the_model_picked_in_another_project_on_that_machine(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let host = fixture.machine.host();
    let mut watcher = fixture.runtime.block_on(Watcher::of(host));
    fixture.runtime.block_on(watcher.decide(loft_protocol::DecisionKind::Deny));
    fixture.runtime.block_on(watcher.until(ended));
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project: fixture.the_project_named(PROJECT) }, cx);
    let row = SharedString::from(format!("thread-{}", watcher.thread_id()));
    fixture.tap(row.clone(), cx);
    fixture.tap("model-picker", cx);
    fixture.tap("sheet-model-0", cx);
    fixture.wait("sheet-content", true, cx);
    fixture.tap("chat-back", cx);
    fixture.wait(row, false, cx);
    fixture.tap("chat-back", cx);
    fixture.wait("chat-back", true, cx);

    let web = fixture.runtime.block_on(async {
        fixture.machine.connect().await.unwrap().0.call(calls::open_project(fixture.machine.home().join("web"))).await.unwrap()
    });
    let dir = web.dir.to_string_lossy().into_owned();
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project: web }, cx);
    fixture.tap("new-thread", cx);
    fixture.wait_until("the new project uses Script Fast", || {
        fixture.threads_in(&dir).iter().any(|thread| thread.harness == host.agent() && thread.model.as_deref() == Some("script-fast"))
    }, cx);
}

/// The composer's pill opens the sheet of the agents, the models and the
/// other settings, where a setting's own page sets it on the thread.
#[gpui_kit::test]
fn the_model_sheet_sets_the_thread_s_permissions(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.tap(SharedString::from(format!("thread-{}", watcher.thread_id())), cx);
    fixture.tap("model-picker", cx);
    fixture.wait(SharedString::from(format!("sheet-agent-{}", HarnessId::CODEX)), false, cx);
    fixture.check_sheet_header("Agent & model", cx);
    fixture.tap("sheet-permissions", cx);
    fixture.check_sheet_header("Permissions", cx);
    fixture.tap("sheet-mode-Plan", cx);
    fixture.wait("sheet-permissions", false, cx);
    let planned = fixture.runtime.block_on(watcher.until(|model| model.thread.permission_mode == Some(PermissionMode::ReadOnly)));
    assert_eq!(planned.thread.permission_mode, Some(PermissionMode::ReadOnly));
}

#[gpui_kit::test]
fn dragging_an_agent_chip_dismisses_the_model_sheet_without_switching(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    use TouchPhase::{Started, Moved, Ended};
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    cx.simulate_window_resize(fixture.window, size(px(360.), px(780.)));
    let host = fixture.machine.host();
    let mut watcher = fixture.runtime.block_on(Watcher::of(host));
    fixture.runtime.block_on(watcher.decide(loft_protocol::DecisionKind::AllowOnce));
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.tap(fixture.conversation(), cx);
    fixture.tap("model-picker", cx);
    let chip = SharedString::from(format!("sheet-agent-{}", HarnessId::CODEX));
    fixture.wait(chip.clone(), false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    let (start, pos) = cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        (window.find("sheet-content").bounds().top(), window.find(chip).bounds().center())
    }).unwrap();
    let (x, y) = (f32::from(pos.x), f32::from(pos.y));
    fixture.touch(Started, x, y, cx);
    fixture.touch(Moved, x, y + 100., cx);
    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("sheet-content").bounds().top(), start + px(100.));
    }).unwrap();
    fixture.touch(Ended, x, y + 100., cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.wait("sheet-content", true, cx);
    fixture.tap("model-picker", cx);
    fixture.tap("sheet-permissions", cx);
    fixture.tap("sheet-back", cx);
    fixture.wait("sheet-permissions", false, cx);
    let thread = fixture.threads_in(&host.dir()).into_iter().find(|t| &t.id == watcher.thread_id()).unwrap();
    assert_eq!(thread.harness, host.agent());
}

/// Back returns to the scrolled settings before closing the sheet.
#[gpui_kit::test]
fn back_returns_to_settings_then_closes_the_model_sheet(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    use TouchPhase::{Started, Moved, Ended};
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some()));
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.tap(SharedString::from(format!("thread-{}", watcher.thread_id())), cx);
    cx.simulate_window_resize(fixture.window, size(px(360.), px(400.)));
    fixture.tap("model-picker", cx);
    // Measure after the model list has replaced its loading placeholder.
    fixture.wait("sheet-model-0", false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    // Agent discovery can add a row above Permissions while the sheet
    // is open. Measure the scroll offset independently of the row layout.
    let body_top = |cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        window.find("sheet-body").bounds().top()
    }).unwrap();
    let initial = body_top(cx);
    fixture.touch(Started, 160., 350., cx);
    fixture.touch(Moved, 160., 100., cx);
    cx.executor().advance_clock(Duration::from_millis(200));
    fixture.touch(Ended, 160., 100., cx);
    // Let the overscroll bounce settle before comparing the saved position.
    cx.executor().advance_clock(Duration::from_secs(1));
    let scrolled = body_top(cx);
    assert!(scrolled < initial);
    fixture.tap("sheet-permissions", cx);
    fixture.check_sheet_header("Permissions", cx);
    assert!(fixture.back(cx));
    fixture.wait("sheet-permissions", false, cx);
    assert_eq!(body_top(cx), scrolled);
    fixture.tap("sheet-permissions", cx);
    fixture.tap("sheet-back", cx);
    assert_eq!(body_top(cx), scrolled);
    assert!(fixture.back(cx), "Back with the sheet open closed the app");
    fixture.wait("sheet-permissions", true, cx);
    assert!(fixture.shows(&"model-picker".into(), cx), "Back left the chat");
}

#[gpui_kit::test]
fn pulling_down_moves_the_artifacts_sheet_and_dismisses_without_selecting(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    use TouchPhase::{Started, Moved, Ended, Cancelled};
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    cx.simulate_window_resize(fixture.window, size(px(360.), px(780.)));
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.tap(fixture.conversation(), cx);
    let top = |cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        window.try_find("sheet-content").map(|sheet| f32::from(sheet.bounds().top()))
    }).unwrap();
    fixture.tap("thread-work", cx);
    fixture.wait("work-empty", false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    let start = top(cx).unwrap();
    let y = start + 14.;
    fixture.touch(Started, 180., y, cx);
    for drag in [24., 98., 54.] {
        fixture.touch(Moved, 180., y + drag, cx);
        assert_eq!(top(cx), Some(start + drag));
    }
    fixture.touch(Cancelled, 180., y + 54., cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    assert_eq!(top(cx), Some(start));
    fixture.touch(Started, 180., y, cx);
    fixture.touch(Moved, 180., y + 20., cx);
    fixture.touch(Ended, 180., y + 20., cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    assert_eq!(top(cx), Some(start));

    let row = cx.update_window(fixture.window, |_, window, _| window.find("work-empty").bounds().center()).unwrap();
    let (x, y) = (f32::from(row.x), f32::from(row.y));
    fixture.touch(Started, x, y, cx);
    fixture.touch(Moved, x, y + 92., cx);
    assert_eq!(top(cx), Some(start + 92.));
    fixture.touch(Ended, x, y + 92., cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.wait("sheet-content", true, cx);
    assert!(fixture.shows(&"model-picker".into(), cx));
    fixture.tap("thread-work", cx);
    fixture.wait("work-empty", false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    assert_eq!(top(cx), Some(start));
    // The old close-button area is now part of the header. Only a tap
    // outside the panel should dismiss it.
    for (x, y, dismissed) in [(339., start + 62., false), (180., start - 20., true)] {
        for event in tap_events(gpui_kit::point(px(x), px(y))) {
            cx.update_window(fixture.window, |_, window, cx| window.dispatch_event(event, cx)).unwrap();
        }
        cx.executor().advance_clock(Duration::from_millis(200));
        fixture.wait("sheet-content", dismissed, cx);
        assert_eq!(top(cx).is_none(), dismissed);
    }
}

#[gpui_kit::test]
fn pulling_down_in_a_scrolled_sheet_scrolls_back_before_dismissal(cx: &mut TestAppContext) {
    use gpui_kit::component::menu::PopupMenuItem;
    use gpui_kit::{px, size};
    use TouchPhase::{Started, Moved, Ended};
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    cx.simulate_window_resize(fixture.window, size(px(360.), px(480.)));
    let closed = Rc::new(std::cell::Cell::new(0));
    let count = closed.clone();
    cx.update_window(fixture.window, |_, window, cx| {
        let items = (0..20).map(|i| PopupMenuItem::new(format!("Entry {i}")).on_click(|_, _, _| panic!("drag selected an item"))).collect();
        code_code_touch_kit::open_menu(code_code_touch_kit::SheetHeader::new("Test", gpui_kit::assets::IconName::List), items, move |_| count.set(count.get() + 1), window, cx);
    }).unwrap();
    fixture.wait("sheet-content", false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    let positions = |cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        (window.find("sheet-content").bounds().top(), window.find_by_label("Entry 4").bounds().top())
    }).unwrap();
    let (sheet, row) = positions(cx);
    fixture.touch(Started, 160., 300., cx);
    fixture.touch(Moved, 160., 200., cx);
    cx.executor().advance_clock(Duration::from_millis(200));
    fixture.touch(Ended, 160., 200., cx);
    let (after, scrolled) = positions(cx);
    assert_eq!(after, sheet);
    assert!(scrolled < row);
    fixture.touch(Started, 160., 200., cx);
    fixture.touch(Moved, 160., 290., cx);
    assert_eq!(positions(cx).0, sheet);
    fixture.touch(Moved, 160., 390., cx);
    fixture.touch(Ended, 160., 390., cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    assert_eq!(positions(cx), (sheet, row));
    assert_eq!(closed.get(), 0);

    // Even deep in the list the handle can always take the sheet away.
    fixture.touch(Started, 160., 300., cx);
    fixture.touch(Moved, 160., 175., cx);
    cx.executor().advance_clock(Duration::from_millis(200));
    fixture.touch(Ended, 160., 175., cx);
    assert!(positions(cx).1 < row);
    let handle = f32::from(sheet) + 18.;
    fixture.touch(Started, 180., handle, cx);
    fixture.touch(Moved, 180., handle + 110., cx);
    fixture.touch(Ended, 180., handle + 110., cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.wait("sheet-content", true, cx);
    assert_eq!(closed.get(), 1);
}

#[gpui_kit::test]
fn back_closes_the_artifacts_menu_without_leaving_chat(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.tap(fixture.conversation(), cx);
    fixture.tap("thread-work", cx);
    fixture.wait("work-empty", false, cx);
    let top = |cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        window.find("sheet-content").bounds().top()
    }).unwrap();
    cx.executor().advance_clock(Duration::from_millis(75));
    let halfway = top(cx);
    cx.executor().advance_clock(Duration::from_millis(75));
    let open = top(cx);
    assert!((halfway - open - gpui_kit::px(50.)).abs() < gpui_kit::px(1.));
    assert!(fixture.press_back(cx));
    cx.executor().advance_clock(Duration::from_millis(75));
    assert_eq!(top(cx), halfway);
    assert!(fixture.press_back(cx), "another Back must not reach the chat");
    cx.executor().advance_clock(Duration::from_millis(75));
    fixture.wait("work-empty", true, cx);
    assert!(fixture.shows(&"model-picker".into(), cx));
}

/// System navigation still works when GPUI has no focused control.
#[gpui_kit::test]
fn back_from_chat_without_a_visible_focus_target_returns_to_threads(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    let row = fixture.conversation();
    fixture.tap(row.clone(), cx);
    fixture.wait("model-picker", false, cx);
    cx.update_window(fixture.window, |_, window, cx| window.disable_focus(cx)).unwrap();
    assert!(fixture.back(cx), "Android would close the app from chat");
    fixture.wait(row, false, cx);
    assert_eq!(fixture.screens(cx), 2);
    assert!(fixture.back(cx));
    fixture.wait(fixture.of_machine("machine-{id}"), false, cx);
}

/// Back while the composer holds the keys leaves the thread for the chat's
/// list of threads, and only it, as Back without them does.
#[gpui_kit::test]
fn back_from_a_focused_field_leaves_only_its_thread(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.tap(SharedString::from(format!("thread-{}", watcher.thread_id())), cx);
    fixture.tap("input-state", cx);
    fixture.type_text("Then push it", cx);
    assert!(fixture.back(cx), "Back from the field closed the app");
    fixture.wait("new-thread", false, cx);
    assert!(!fixture.shows(&"send".into(), cx), "Back stayed in the thread");
    assert_eq!(fixture.screens(cx), 2, "Back left the project");
}

/// `/model` opens the same sheet as the composer's pill.
#[gpui_kit::test]
fn the_model_command_opens_the_model_sheet(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.tap(SharedString::from(format!("thread-{}", watcher.thread_id())), cx);
    fixture.tap("input-state", cx);
    fixture.type_text("/model", cx);
    fixture.tap("send", cx);
    fixture.wait("sheet-permissions", false, cx);
}

#[gpui_kit::test]
fn a_change_opens_its_diff_and_run_starts_the_project(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.open_page("changes", cx);
    fixture.tap("change-0", cx);
    fixture.wait("diff-lines", false, cx);
    fixture.wait("diff-context-3", false, cx);
    fixture.tap("context-more", cx);
    fixture.wait("diff-context-4", false, cx);
    fixture.tap("context-less", cx);
    fixture.wait("diff-context-3", false, cx);
    for _ in 0..4 {
        fixture.tap("context-less", cx);
    }
    fixture.wait("diff-context-0", false, cx);
    fixture.tap("back", cx);
    fixture.tap("change-0", cx);
    fixture.wait("diff-context-0", false, cx);
    assert_eq!(fixture.machine.calls("read_file"), 0);
    fixture.tap_label("View file", cx);
    fixture.wait("file-lines", false, cx);
    assert_eq!(fixture.machine.calls("read_file"), 1);
    fixture.tap("back", cx);
    fixture.wait("diff-context-0", false, cx);
    fixture.tap("back", cx);
    fixture.tap(destination("run"), cx);
    fixture.tap("start", cx);
    fixture.wait("stop", false, cx);
    fixture.tap("stop", cx);
    fixture.wait("start", false, cx);
}

#[gpui_kit::test]
fn selecting_a_make_task_does_not_start_it(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    fixture.machine.offer_make_tasks();
    let project = fixture.the_project_named(PROJECT);
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project }, cx);
    fixture.open_page("run", cx);
    fixture.tap("Make task", cx);
    fixture.tap("make-test", cx);
    fixture.wait_until("selecting a Make task", || fixture.machine.calls("set_run_options") == 1, cx);
    assert_eq!(fixture.machine.calls("start"), 0);
}

/// Run lists the project's shells: one opens on the whole screen, takes a
/// line typed in it, and is listed when back; one closed with its × or with
/// `exit` takes its screen back, gone from the list.
#[gpui_kit::test]
fn shells_open_on_their_own_screen_and_leave_the_list_once_closed(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.open_page("run", cx);
    fixture.tap("open-terminal", cx);
    fixture.wait("terminal-grid", false, cx);
    fixture.tap("terminal-grid", cx);
    fixture.type_text("test", cx);
    fixture.wait_until("input before Enter", || fixture.machine.terminal_line("terminal-1").as_deref() == Some("test"), cx);
    fixture.tap("terminal-ctrl", cx);
    fixture.type_text("c", cx);
    fixture.tap("terminal-up", cx);
    fixture.wait_until("Ctrl+C then Up", || fixture.machine.terminal_line("terminal-1").as_deref() == Some("\x1b[A"), cx);
    fixture.tap("terminal-ctrl", cx);
    fixture.type_text("c", cx);
    fixture.type_text("ls -la", cx);
    fixture.tap("terminal-enter", cx);
    fixture.wait_until("the line in the shell", || fixture.machine.typed("terminal-1") == Some(vec!["ls -la".to_owned()]), cx);
    fixture.tap("back", cx);
    fixture.wait("terminal-terminal-1", false, cx);

    fixture.tap("open-terminal", cx);
    fixture.wait("terminal-grid", false, cx);
    fixture.tap("close-terminal", cx);
    fixture.wait("open-terminal", false, cx);
    fixture.wait("terminal-terminal-2", true, cx);
    assert_eq!(fixture.machine.typed("terminal-2"), None);

    fixture.tap("terminal-terminal-1", cx);
    fixture.wait("terminal-grid", false, cx);
    fixture.tap("terminal-grid", cx);
    fixture.type_text("exit", cx);
    fixture.tap("terminal-enter", cx);
    fixture.wait("open-terminal", false, cx);
    fixture.wait("terminal-terminal-1", true, cx);
    assert!(fixture.shows(&"start".into(), cx), "Run doesn't offer to start the project");
    assert!(!fixture.shows(&"run-error".into(), cx), "Run says the closed shell is an error");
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

#[gpui_kit::test]
fn the_changes_show_as_a_tree_or_a_list_filter_and_revert(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.open_page("changes", cx);
    fixture.wait_for_badge(cx);
    fixture.wait("changes-count", false, cx);
    fixture.finish_page_entrance(cx);
    for width in [gpui_kit::px(320.), gpui_kit::px(360.)] {
        cx.simulate_window_resize(fixture.window, gpui_kit::size(width, gpui_kit::px(780.)));
        cx.run_until_parked();
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            let mut edge = gpui_kit::px(0.);
            assert!(window.try_find(destination("search")).is_none());
            assert!(window.try_find(destination("home")).is_none());
            for id in [destination("explorer"), destination("changes"), destination("run"), destination("chat")] {
                let bounds = window.find(id.clone()).bounds();
                assert!(bounds.left() >= edge && bounds.right() <= width, "{id:?} overlaps or leaves the screen at {bounds:?}");
                assert!(bounds.size.width >= gpui_kit::px(44.) && bounds.size.height >= gpui_kit::px(44.), "{id:?} too small at {bounds:?}");
                edge = bounds.right();
            }
            let first = window.find(destination("explorer")).bounds();
            let last = window.find(destination("run")).bounds();
            let chat = window.find(destination("chat")).bounds();
            assert_eq!(first.left(), gpui_kit::px(23.), "the toolbar needs its outer margin and inner padding");
            assert_eq!(last.size.height, gpui_kit::px(47.));
            assert_eq!(width - chat.right(), gpui_kit::px(23.));
            assert_eq!(chat.size.height, last.size.height);
            assert!((chat.size.width - last.size.width).abs() <= gpui_kit::px(1.));
            for id in ["changes-as-list", "changes-as-tree"] {
                let bounds = window.find(id).bounds();
                assert_eq!(bounds.size, gpui_kit::size(gpui_kit::px(44.), gpui_kit::px(44.)), "{id}");
            }
        }).unwrap();
    }
    const LAYOUTS: [(&str, &str); 2] = [("changes-as-list", "List"), ("changes-as-tree", "Tree")];
    let initial = cx.update_window(fixture.window, |_, window, _| segment_shapes(window, LAYOUTS)).unwrap();
    fixture.tap("change-folder-src/", cx);
    fixture.wait("change-0", true, cx);
    fixture.tap("changes-as-list", cx);
    fixture.wait("change-0", false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(segment_shapes(window, LAYOUTS), initial);
    }).unwrap();
    assert!(!fixture.shows(&"change-folder-src/".into(), cx), "the list shows folders");

    fixture.tap_label("Filter changes", cx);
    fixture.type_text("readme", cx);
    fixture.wait("change-0", true, cx);
    for _ in "readme".chars() {
        cx.update_window(fixture.window, |_, window, cx| window.dispatch_keystroke(Keystroke::parse("backspace").unwrap(), cx)).unwrap();
    }
    fixture.type_text("SESSION", cx);
    fixture.wait("change-0", false, cx);

    fixture.long_press("change-0", cx);
    fixture.check_sheet_header("File changes", cx);
    fixture.tap_label("Revert", cx);
    fixture.tap_label("Revert", cx);
    fixture.wait("change-0", true, cx);
}

/// Check the button bounds, the selected pill and the badge anchored to the Changes icon.
#[gpui_kit::test]
fn project_icons_keep_their_shape_and_position_across_pages(cx: &mut TestAppContext) {
    const PAGES: [&str; 4] = ["explorer", "changes", "run", "chat"];
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: fixture.the_project_named(PROJECT) }, cx);
    fixture.tap(fixture.conversation(), cx);
    fixture.wait("thread-work", false, cx);
    fixture.wait_for_badge(cx);
    let geometry = |selected: &'static str, cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        let bounds = |page| window.find(destination(page)).bounds().scale(window.scale_factor());
        let changes = bounds("changes");
        let active = bounds(selected);
        let quads = window.painted_quads();
        let badge = quads.iter().find(|q| {
            changes.contains(&q.bounds.center()) && q.bounds.size.height < changes.size.height && q.corner_radii.top_left.0 > 0.
        }).expect("Changes badge");
        let pill = quads.iter().find(|q| q.bounds == active && q.corner_radii.top_left.0 > 0.).expect("selected tab");
        (PAGES.map(bounds), pill.corner_radii, badge.bounds)
    }).unwrap();
    for width in [320., 360., 412.] {
        cx.simulate_window_resize(fixture.window, gpui_kit::size(gpui_kit::px(width), gpui_kit::px(780.)));
        let expected = geometry("chat", cx);
        for page in PAGES {
            fixture.tap(destination(page), cx);
            assert_eq!(geometry(page, cx), expected, "tab geometry changed on {page} at width {width}");
        }
    }
}

/// Navigate from a conversation to Explorer and back. The toolbar follows
/// the open thread and disappears when Back returns to the list.
#[gpui_kit::test]
fn the_project_toolbar_follows_the_open_thread(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    let thread = fixture.conversation();
    fixture.open_page("explorer", cx);
    // The project's folder holds src, which holds session.rs.
    fixture.tap("explorer-src", cx);
    fixture.tap("explorer-session.rs", cx);
    fixture.wait("file-lines", false, cx);
    fixture.tap("back", cx);
    fixture.tap("back", cx);
    fixture.wait("explorer-session.rs", true, cx);
    fixture.wait("explorer-src", false, cx);
    assert!(fixture.shows(&destination("run"), cx), "back from a folder left the explorer");

    fixture.tap(destination("chat"), cx);
    fixture.wait("thread-work", false, cx);
    assert!(!fixture.shows(&"project-toolbar".into(), cx));
    for name in ["explorer", "changes", "run", "chat"] {
        assert!(fixture.shows(&destination(name), cx), "missing chat icon for {name}");
    }
    assert!(!fixture.shows(&"show-threads".into(), cx), "a phone's thread shows a Threads button");
    assert!(fixture.back(cx));
    fixture.wait(thread.clone(), false, cx);
    assert!(!fixture.shows(&destination("run"), cx), "the chat's list of threads shows the bar");
    fixture.open_page("explorer", cx);
    fixture.wait("explorer-src", false, cx);
    fixture.tap("back", cx);
    fixture.wait("explorer-src", true, cx);
    fixture.wait("thread-work", false, cx);
}

/// A search in a project lists the lines that hold the text, and a line opens its file.
#[gpui_kit::test]
fn a_search_finds_the_lines_and_opens_their_file(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.open_page("explorer", cx);
    fixture.tap("explorer-src", cx);
    fixture.wait("explorer-session.rs", false, cx);
    fixture.tap_label("Search in project files", cx);
    fixture.type_text("LAST_USED", cx);
    cx.update_window(fixture.window, |_, window, cx| window.dispatch_keystroke(Keystroke::parse("enter").unwrap(), cx)).unwrap();
    fixture.tap("found-0-0", cx);
    fixture.wait("file-lines", false, cx);
    fixture.tap("back", cx);
    fixture.wait("found-0-0", false, cx);
    fixture.tap("back", cx);
    fixture.wait("explorer-session.rs", false, cx);
    assert!(!fixture.shows(&"found-0-0".into(), cx));
}

#[gpui_kit::test]
fn explorer_waits_for_a_pause_and_cancels_pending_search_on_back(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.open_page("explorer", cx);
    fixture.wait("explorer-src", false, cx);
    fixture.tap_label("Search in project files", cx);
    fixture.type_text("LAST", cx);
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    fixture.type_text("_USED", cx);
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert_eq!(fixture.machine.calls("search_files"), 0);
    cx.executor().advance_clock(Duration::from_millis(200));
    fixture.wait("found-0-0", false, cx);
    fixture.type_text("X", cx);
    assert!(!fixture.shows(&"found-0-0".into(), cx));
    assert!(fixture.back(cx));
    fixture.wait("explorer-src", false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(fixture.machine.calls("search_files"), 1);
}

#[gpui_kit::test]
fn opening_a_folder_adds_a_project_and_shows_its_pages(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    fixture.tap(fixture.of_machine("open-on-{id}"), cx);
    // The home folder holds api, notes and web, folders in that order.
    fixture.tap("entry-2", cx);
    fixture.wait("entry-2", true, cx);
    fixture.tap("open-folder", cx);
    fixture.wait("chat-back", false, cx);
    let Some(Place::Project { project, .. }) = fixture.last(cx) else {
        panic!("the phone doesn't keep that the user is in the project");
    };
    assert_eq!(project.name, "web");
    fixture.tap("chat-back", cx);
    fixture.wait(fixture.of_machine("{id}-project-1"), false, cx);
}

#[gpui_kit::test]
fn a_sql_server_is_added_from_the_machines_form_and_shows_its_pages(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    fixture.tap(fixture.of_machine("open-on-{id}"), cx);
    fixture.tap("form-sql", cx);
    fixture.wait("form-submit", false, cx);
    fixture.tap("form-choice-engine-sql_server", cx);
    fixture.tap("form-test", cx);
    fixture.wait("form-tested", false, cx);
    fixture.tap("form-submit", cx);
    fixture.wait("chat-back", false, cx);
    let Some(Place::Project { project, .. }) = fixture.last(cx) else {
        panic!("the phone doesn't keep that the user is in the project");
    };
    assert_eq!((project.name.as_str(), project.kind.as_str()), ("orders", "sql"));
    fixture.tap("chat-back", cx);
    fixture.wait("form-submit", true, cx);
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

/// A double tap on "Open this folder" asks the machine once and shows the
/// project once, though both taps land before the screen changes.
#[gpui_kit::test]
fn a_double_tap_opens_a_folder_once(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    browse_web(&fixture, cx);
    let gate = fixture.machine.hold_next("OpenProject");
    fixture.tap_at_once(&["open-folder", "open-folder"], cx);
    fixture.wait("opening", false, cx);
    gate.notify_one();
    fixture.wait("chat-back", false, cx);
    fixture.settle(cx);
    assert_eq!(fixture.machine.calls("OpenProject"), 1);
    assert_eq!(fixture.screens(cx), 2, "the project showed more than once");
}

/// A double tap on a project file opens it once, as a double tap on a folder does.
#[gpui_kit::test]
fn a_double_tap_opens_a_project_file_once(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    browse_web(&fixture, cx);
    let gate = fixture.machine.hold_next("OpenProject");
    fixture.tap_at_once(&["entry-0", "entry-0"], cx);
    fixture.wait("opening", false, cx);
    gate.notify_one();
    fixture.wait("chat-back", false, cx);
    fixture.settle(cx);
    assert_eq!(fixture.machine.calls("OpenProject"), 1);
    assert_eq!(fixture.screens(cx), 2, "the project showed more than once");
    let Some(Place::Project { project, .. }) = fixture.last(cx) else {
        panic!("the phone doesn't keep that the user is in the project");
    };
    assert!(project.path.ends_with("web/Web.sln"), "{} opened instead", project.path.display());
}

/// Up and the other rows, tapped while a folder opens, do nothing: the
/// folder that opens is the one asked first.
#[gpui_kit::test]
fn what_is_tapped_while_a_folder_opens_does_nothing(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    browse_web(&fixture, cx);
    let gate = fixture.machine.hold_next("OpenProject");
    fixture.tap_at_once(&["open-folder", "up", "entry-0"], cx);
    fixture.wait("opening", false, cx);
    assert!(!fixture.shows(&"up".into(), cx), "Up shows while the folder opens");
    gate.notify_one();
    fixture.wait("chat-back", false, cx);
    fixture.settle(cx);
    assert_eq!(fixture.machine.calls("OpenProject"), 1);
    let Some(Place::Project { project, .. }) = fixture.last(cx) else {
        panic!("the phone doesn't keep that the user is in the project");
    };
    assert_eq!(project.path, project.dir, "the project file opened instead of the folder");
    assert_eq!(project.name, "web");
}

/// Back while a folder opens stays back: the opening, done later, doesn't
/// bring the user to the project.
#[gpui_kit::test]
fn back_while_a_folder_opens_stays_back(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    browse_web(&fixture, cx);
    let gate = fixture.machine.hold_next("OpenProject");
    fixture.tap("open-folder", cx);
    fixture.wait("opening", false, cx);
    fixture.tap("back", cx);
    fixture.wait("opening", true, cx);
    gate.notify_one();
    fixture.settle(cx);
    assert_eq!(fixture.machine.calls("OpenProject"), 1);
    assert_eq!(fixture.screens(cx), 1, "the late opening changed the screen");
    assert!(!fixture.shows(&"chat-back".into(), cx));
}

/// A project file that fails to open says why over its folder listed again,
/// from where the folder opens when asked again.
#[gpui_kit::test]
fn after_a_failed_opening_the_folder_opens_when_asked_again(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let web = fixture.machine.home().join("web");
    browse_web(&fixture, cx);
    std::fs::remove_file(web.join("Web.sln")).unwrap();
    fixture.tap("entry-0", cx);
    fixture.wait("open-error", false, cx);
    fixture.wait("entry-0", true, cx);
    fixture.tap("open-folder", cx);
    fixture.wait("chat-back", false, cx);
    assert_eq!(fixture.machine.calls("OpenProject"), 2);
    assert_eq!(fixture.screens(cx), 2);
}

/// A folder listed before the machine was connected again is listed again
/// through the new connection, which then opens it.
#[gpui_kit::test]
fn a_folder_listed_before_a_reconnection_opens_through_the_new_one(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    browse_web(&fixture, cx);
    fixture.machine.hang_up();
    fixture.wait_connection("unreachable", |connection| matches!(connection, Connection::Unreachable { .. }), cx);
    cx.executor().advance_clock(Duration::from_secs(2));
    fixture.wait_connection("connected", |connection| matches!(connection, Connection::Connected { .. }), cx);
    fixture.tap("open-folder", cx);
    fixture.wait("chat-back", false, cx);
    assert_eq!(fixture.machine.calls("OpenProject"), 1);
    assert!(!fixture.shows(&"open-error".into(), cx));
}

/// Have the machine open the projects at `opened` first, then open its folder
/// `web` from the phone, the answer lost with the connection, which comes back.
fn open_web_unanswered(fixture: &Fixture, opened: &[PathBuf], cx: &mut TestAppContext) {
    fixture.runtime.block_on(async {
        let session = fixture.machine.connect().await.unwrap().0;
        for path in opened {
            session.call(calls::open_project(path.clone())).await.unwrap();
        }
    });
    browse_web(fixture, cx);
    let asked = fixture.machine.calls("OpenProject") + 1;
    let _held = fixture.machine.hold_next("OpenProject");
    fixture.tap("open-folder", cx);
    fixture.wait_until("the machine was asked", || fixture.machine.calls("OpenProject") == asked, cx);
    fixture.machine.hang_up();
    fixture.wait_connection("unreachable", |connection| matches!(connection, Connection::Unreachable { .. }), cx);
    cx.executor().advance_clock(Duration::from_secs(2));
}

/// The project the user is in, as the phone keeps it.
fn project_in(fixture: &Fixture, cx: &mut TestAppContext) -> RemoteProjectInfo {
    let Some(Place::Project { project, .. }) = fixture.last(cx) else {
        panic!("the phone doesn't keep that the user is in a project");
    };
    project
}

/// An opening whose answer was lost with the connection shows the project
/// when the machine, connected again, lists it.
#[gpui_kit::test]
fn an_opening_that_went_unanswered_shows_the_project_the_machine_lists(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let web = fixture.machine.home().join("web");
    open_web_unanswered(&fixture, std::slice::from_ref(&web), cx);
    fixture.wait("chat-back", false, cx);
    assert_eq!(fixture.screens(cx), 2);
    assert_eq!(project_in(&fixture, cx).path, web);
}

/// A folder and the solution in it are two projects: an unanswered opening of
/// the folder shows the folder's, whichever the machine lists first.
#[gpui_kit::test]
fn an_unanswered_folder_opening_shows_the_folder_listed_after_its_solution(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let web = fixture.machine.home().join("web");
    open_web_unanswered(&fixture, &[web.join("Web.sln"), web.clone()], cx);
    fixture.wait("chat-back", false, cx);
    assert_eq!(project_in(&fixture, cx).path, web);
}

/// As [`an_unanswered_folder_opening_shows_the_folder_listed_after_its_solution`],
/// the machine listing the folder first.
#[gpui_kit::test]
fn an_unanswered_folder_opening_shows_the_folder_listed_before_its_solution(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let web = fixture.machine.home().join("web");
    open_web_unanswered(&fixture, &[web.clone(), web.join("Web.sln")], cx);
    fixture.wait("chat-back", false, cx);
    assert_eq!(project_in(&fixture, cx).path, web);
}

/// An unanswered opening of a folder the machine doesn't list, only the
/// solution in it, shows nothing for it: it says why over the folder, which
/// opens when asked again.
#[gpui_kit::test]
fn an_unanswered_folder_opening_never_shows_its_solution_for_it(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let web = fixture.machine.home().join("web");
    open_web_unanswered(&fixture, &[web.join("Web.sln")], cx);
    fixture.wait("open-error", false, cx);
    assert_eq!(fixture.screens(cx), 2, "the phone left the folders");
    fixture.tap("open-folder", cx);
    fixture.wait("chat-back", false, cx);
    assert_eq!(project_in(&fixture, cx).path, web);
}

#[gpui_kit::test]
fn a_machine_that_hangs_up_is_reached_again(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let project = fixture.of_machine("{id}-project-0");
    fixture.wait(project.clone(), false, cx);
    fixture.machine.hang_up();
    fixture.wait_connection("unreachable", |connection| matches!(connection, Connection::Unreachable { .. }), cx);
    fixture.wait(project.clone(), true, cx);
    cx.executor().advance_clock(Duration::from_secs(2));
    fixture.wait(project, false, cx);
}

#[gpui_kit::test]
fn the_screen_of_a_machine_leaves_for_the_projects_once_it_is_online(cx: &mut TestAppContext) {
    let fixture = Fixture::at(cx, Layout::Phone, |machine| Place::Machine { machine });
    fixture.wait(fixture.of_machine("{id}-project-0"), false, cx);
    assert!(!fixture.shows(&"back".into(), cx), "the machine's screen stayed once it was online");
    assert_eq!(fixture.last(cx), None);
}

#[gpui_kit::test]
fn the_phone_comes_back_to_the_project_the_user_was_in(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let fixture = Fixture::at(cx, Layout::Phone, |machine| Place::Lead { machine, home: home.path().to_string_lossy().into_owned() });
    fixture.wait("chat-back", false, cx);
    assert!(!fixture.shows(&destination("changes"), cx), "the Lead has no changes of its own");
    fixture.tap("chat-back", cx);
    fixture.wait(fixture.of_machine("machine-{id}"), false, cx);
    assert_eq!(fixture.last(cx), None);
}

impl Fixture {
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
}

/// The events of a finger tapping at `position`: it comes over it, presses and lifts.
fn tap_events(position: Point<Pixels>) -> [PlatformInput; 3] {
    [
        PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: None, modifiers: Modifiers::default() }),
        PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position, modifiers: Modifiers::default(), click_count: 1, first_mouse: false }),
        PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position, modifiers: Modifiers::default(), click_count: 1 }),
    ]
}

/// A machine first met asks for the password showing the host key it showed:
/// the phone keeps it at once, and the password goes only to a machine showing it.
#[gpui_kit::test]
fn the_password_goes_only_to_the_host_key_seen_first(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, None, Some("secret"), |_| None);
    fixture.tap(fixture.of_machine("machine-{id}"), cx);
    fixture.wait("sign-in", false, cx);
    let kept = fixture.phone.read_with(cx, |phone, cx| phone.fleet().read(cx).profiles().machine(&fixture.profile.id).unwrap().fingerprint.clone());
    assert_eq!(kept.as_deref(), Some(FINGERPRINT));

    fixture.machine.change_host_key("SHA256:someone-in-between");
    fixture.type_text("secret", cx);
    fixture.tap("sign-in", cx);
    fixture.wait_connection("refused for its key", |connection| matches!(connection, Connection::Untrusted(_)), cx);
    fixture.machine.change_host_key(FINGERPRINT);
    fixture.phone.update(cx, |phone, cx| {
        let machine = phone.fleet().read(cx).connected(&fixture.profile.id).unwrap().clone();
        machine.update(cx, |machine, cx| machine.connect(cx));
    });
    fixture.wait_connection("asking for the password still", |connection| matches!(connection, Connection::PasswordNeeded { refused: false }), cx);
}

/// A host key the phone can't keep stops the connection and says why, rather
/// than trusting the machine again blindly next time.
#[cfg(unix)]
#[gpui_kit::test]
fn a_host_key_that_cannot_be_kept_stops_the_connection(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt as _;
    let read_only = |dir: &std::path::Path| std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    let fixture = Fixture::launch(cx, Layout::Phone, None, None, |_| None, read_only);
    let phone_dir = fixture.home.path().join("phone");
    fixture.wait_connection("stopped", |connection| matches!(connection, Connection::Unreachable { retrying: false, reason } if reason.contains("host key")), cx);
    std::fs::set_permissions(&phone_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(!fixture.shows(&fixture.of_machine("{id}-project-0").into(), cx), "the projects showed through a key not kept");
}

/// Reverting a folder while the filter hides some of its files reverts only
/// those shown, and the confirmation says which.
#[gpui_kit::test]
fn reverting_a_filtered_folder_leaves_its_hidden_files(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let hidden = api.dir.join("src/notes.txt");
    std::fs::write(&hidden, "mine").unwrap();
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.open_page("changes", cx);
    fixture.wait("change-1", false, cx);
    fixture.tap_label("Filter changes", cx);
    fixture.type_text("session", cx);
    fixture.wait("change-1", true, cx);

    fixture.long_press("change-folder-src/", cx);
    fixture.check_sheet_header("Folder changes", cx);
    fixture.tap_label("Revert", cx);
    fixture.tap_label("Revert", cx);
    fixture.wait("change-0", true, cx);
    assert_eq!(std::fs::read_to_string(&hidden).unwrap(), "mine");
}

/// A revert confirmed while the machine is away is refused, rather than
/// waiting for the next connection to undo what was written since.
#[gpui_kit::test]
fn a_revert_goes_only_through_the_connection_it_was_seen_through(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let file = api.dir.join("src/session.rs");
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.open_page("changes", cx);
    fixture.wait("change-0", false, cx);
    fixture.machine.hang_up();
    fixture.wait_connection("unreachable", |connection| matches!(connection, Connection::Unreachable { .. }), cx);
    fixture.long_press("change-0", cx);
    fixture.tap_label("Revert", cx);
    fixture.tap_label("Revert", cx);
    fixture.tap("back", cx);
    fixture.wait("chat-back", false, cx);
    std::fs::write(&file, "new work").unwrap();
    cx.executor().advance_clock(Duration::from_secs(2));
    fixture.wait_connection("connected", |connection| matches!(connection, Connection::Connected { .. }), cx);
    fixture.wait_until("the changes read again", || fixture.machine.calls("get_git_changes") >= 2, cx);
    assert_eq!(fixture.machine.calls("revert_git_changes"), 0);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "new work");
}

/// A file edited on the computer while the question of its revert is open
/// keeps the edit: the machine refuses the revert, as the file isn't what the
/// phone showed any more, and the phone says so over the changes read again.
#[gpui_kit::test]
fn a_revert_of_a_file_edited_since_it_was_shown_is_refused(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let file = api.dir.join("src/session.rs");
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.open_page("changes", cx);
    fixture.wait("change-0", false, cx);
    fixture.long_press("change-0", cx);
    fixture.tap_label("Revert", cx);
    std::fs::write(&file, "new work from the desktop").unwrap();
    fixture.tap_label("Revert", cx);
    fixture.wait("changes-error", false, cx);
    fixture.wait_until("the changes read again", || fixture.machine.calls("get_git_changes") >= 2, cx);
    assert_eq!(fixture.machine.calls("revert_git_changes"), 1);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "new work from the desktop");
}

/// The changes shown again while a revert runs aren't read meanwhile: what
/// shows after it is what it answered with, never a read from before it.
#[gpui_kit::test]
fn changes_shown_again_while_a_revert_runs_are_what_it_left(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.open_page("changes", cx);
    fixture.wait("change-0", false, cx);
    let read = fixture.machine.calls("get_git_changes");
    let gate = fixture.machine.hold_next("revert_git_changes");
    fixture.long_press("change-0", cx);
    fixture.tap_label("Revert", cx);
    fixture.tap_label("Revert", cx);
    fixture.tap(destination("explorer"), cx);
    fixture.tap(destination("changes"), cx);
    gate.notify_one();
    fixture.wait_until("the revert", || fixture.machine.calls("revert_git_changes") == 1, cx);
    fixture.settle(cx);
    assert_eq!(fixture.machine.calls("get_git_changes"), read, "the changes were read while the revert ran");
    fixture.wait("change-0", true, cx);
}

/// Forgetting a machine ends its connection: nothing of the phone watches it any more.
#[gpui_kit::test]
fn forgetting_a_machine_ends_its_connection(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    fixture.wait(fixture.of_machine("{id}-project-0"), false, cx);
    assert_eq!(fixture.machine.watching(), 1);
    fixture.long_press(fixture.of_machine("machine-{id}"), cx);
    assert!(fixture.shows(&"sheet-content".into(), cx));
    fixture.tap_label("Remove Scripted", cx);
    fixture.wait("add-first-machine", false, cx);
    fixture.wait_until("the watch ended", || fixture.machine.watching() == 0, cx);
}

/// A machine the phone can't write that it forgot stays: listed, connected,
/// and there after a restart.
#[cfg(unix)]
#[gpui_kit::test]
fn a_machine_that_cannot_be_forgotten_stays_connected(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt as _;
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    fixture.wait(fixture.of_machine("{id}-project-0"), false, cx);
    let phone_dir = fixture.home.path().join("phone");
    std::fs::set_permissions(&phone_dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    fixture.long_press(fixture.of_machine("machine-{id}"), cx);
    assert!(fixture.shows(&"sheet-content".into(), cx));
    fixture.tap_label("Remove Scripted", cx);
    fixture.settle(cx);
    std::fs::set_permissions(&phone_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(fixture.shows(&fixture.of_machine("{id}-project-0").into(), cx), "the machine left the list");
    assert_eq!(fixture.machine.watching(), 1, "the connection ended");
    let again = Profiles::load(&phone_dir).unwrap();
    assert!(again.machine(&fixture.profile.id).is_some(), "the machine was gone after a restart");
}

/// Back from the Run page stops reading the run.
#[gpui_kit::test]
fn back_from_run_stops_reading_it(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.open_page("run", cx);
    fixture.wait("start", false, cx);
    fixture.tap("back", cx);
    fixture.wait("chat-back", false, cx);
    let read = fixture.machine.calls("get_status");
    for _ in 0..3 {
        cx.executor().advance_clock(POLL_WAIT);
        cx.run_until_parked();
    }
    assert_eq!(fixture.machine.calls("get_status"), read);
}

/// How long the Run page waits between its reads, and a little more.
const POLL_WAIT: Duration = Duration::from_millis(2100);

/// A plain folder has nothing to run: the Run page of a thread of it says so
/// and offers neither Start nor Stop.
#[gpui_kit::test]
fn a_folder_offers_nothing_to_run(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let web = fixture.home.path().join("machine/web").to_string_lossy().into_owned();
    let thread = fixture.runtime.block_on(fixture.machine.host().draft_thread(web, None, "Add a page")).unwrap();
    fixture.tap(fixture.of_machine("open-on-{id}"), cx);
    fixture.tap("entry-2", cx);
    fixture.wait("entry-2", true, cx);
    fixture.tap("open-folder", cx);
    fixture.tap(SharedString::from(format!("thread-{thread}")), cx);
    fixture.tap(destination("run"), cx);
    fixture.wait("nothing-to-run", false, cx);
    assert!(!fixture.shows(&"start".into(), cx) && !fixture.shows(&"stop".into(), cx));
}

/// The pages of a thread made in a workspace of its project act on that
/// workspace, through the thread; those of one made before act on the project.
#[gpui_kit::test]
fn the_pages_of_a_thread_act_on_the_workspace_it_works_in(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let conversation = fixture.conversation();
    let api = fixture.the_project_named(PROJECT);
    let dir = api.dir.to_string_lossy().into_owned();
    let binding = IdeBinding {
        project_path: api.path.to_string_lossy().into_owned(),
        project_kind: api.kind.clone(),
        choice: LOCAL_CHOICE.to_owned(),
        provisioning: REUSE_ORIGINAL.to_owned(),
        settings: None,
        label: None,
        files: true,
        request_id: "bound".to_owned(),
        made_as: None,
    };
    let bound = fixture.runtime.block_on(fixture.machine.host().draft_thread(dir, Some(binding), "Look around")).unwrap();
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.tap(SharedString::from(format!("thread-{bound}")), cx);
    fixture.tap(destination("explorer"), cx);
    fixture.wait("explorer-src", false, cx);
    let in_thread = fixture.machine.calls("list_files in a thread");
    assert!(in_thread >= 1, "the Explorer didn't list the thread's workspace");

    let listed = fixture.machine.calls("list_files");
    fixture.tap(destination("chat"), cx);
    fixture.tap("chat-back", cx);
    fixture.tap(conversation, cx);
    fixture.tap(destination("explorer"), cx);
    fixture.wait_until("the project listed", || fixture.machine.calls("list_files") > listed, cx);
    assert_eq!(fixture.machine.calls("list_files in a thread"), in_thread, "the project was listed through a thread");
}

/// A new thread of a project whose plugin offers more than one place to work
/// asks where, then that place's settings, the machine refusing them unfilled;
/// the thread is made where they say, and stays there once it was sent a message.
#[gpui_kit::test]
fn a_new_thread_is_made_where_the_person_chose_it_works(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let notes = fixture.runtime.block_on(async { fixture.machine.connect().await.unwrap().0.call(calls::open_project(fixture.machine.home().join("notes"))).await.unwrap() });
    let dir = notes.dir.to_string_lossy().into_owned();
    fixture.open_with_the_scripted_agent(notes, cx);
    fixture.tap("new-thread", cx);
    fixture.tap("form-choice-workspace-sandbox", cx);
    fixture.tap("thread-form-submit", cx);
    fixture.wait("form-choice-workspace-sandbox", true, cx);
    fixture.tap("thread-form-submit", cx);
    fixture.wait("thread-form-error", false, cx);
    fixture.tap("input-state", cx);
    fixture.type_text("orders", cx);
    fixture.tap("thread-form-submit", cx);
    fixture.wait("thread-form", true, cx);
    fixture.tap("input-state", cx);
    fixture.type_text("Look around", cx);
    fixture.tap("send", cx);
    let in_sandbox = || fixture.threads_in(&dir).into_iter().find(|thread| thread.ide_binding.as_ref().is_some_and(|binding| binding.choice == "sandbox"));
    fixture.wait_until("the thread sent its first message", || in_sandbox().is_some_and(|thread| thread.started_at_ms.is_some()), cx);

    let thread = in_sandbox().unwrap();
    assert_eq!(thread.ide_binding.as_ref().and_then(|binding| binding.label.as_deref()), Some("Sandbox orders"));
    let moved = fixture.runtime.block_on(fixture.machine.host().move_thread(thread.id, thread.workspace_revision, WorkIn::Local));
    assert!(moved.is_err(), "a thread that started moved");
}

#[gpui_kit::test]
fn picking_an_existing_thread_supersedes_a_pending_workspace_choice(cx: &mut TestAppContext) {
    use agent_chat_ui::project_threads::CreationState;
    use agent_chat_ui::store::StoreEvent;

    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    fixture.open_scripted_draft(fixture.the_project_named(PROJECT), "Keep this", cx);
    let store = fixture.phone.read_with(cx, |phone, cx| {
        let project = phone.screens.last().unwrap().view.clone().downcast::<project::ProjectScreen>().ok().unwrap();
        project.read(cx).chat_store().unwrap().clone()
    });
    let requests = Rc::new(RefCell::new(Vec::new()));
    let seen = requests.clone();
    let _events = fixture.phone.update(cx, |_, cx| {
        cx.subscribe(&store, move |_, _, event: &StoreEvent, _| {
            if let StoreEvent::ConfigureThread { request } = event {
                seen.borrow_mut().push(request.clone());
            }
        })
    });
    store.update(cx, |store, cx| {
        let original = store.selected.clone().unwrap();
        store.set_creation(CreationState::Loading, cx);
        store.new_thread(cx);
        store.select_thread(original.clone(), cx);
        store.set_creation(CreationState::Asks, cx);
        assert_eq!(store.selected.as_ref(), Some(&original));
    });
    assert!(requests.borrow().is_empty());

    store.update(cx, |store, cx| {
        store.new_thread(cx);
        store.set_creation(CreationState::Asks, cx);
        store.new_thread(cx);
    });
    let requests = requests.borrow();
    assert_eq!(requests.len(), 2);
    store.update(cx, |store, cx| {
        store.cancel_configuration(&requests[0], cx);
        assert!(store.configuring(&requests[1]));
        store.cancel_configuration(&requests[1], cx);
        assert!(!store.configuring(&requests[1]));
    });
}

#[gpui_kit::test]
fn the_project_picker_moves_a_draft_and_back_returns_to_the_new_projects_threads(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let web = fixture.runtime.block_on(async {
        fixture.machine.connect().await.unwrap().0.call(calls::open_project(fixture.machine.home().join("web"))).await.unwrap()
    });
    let row = |project: &RemoteProjectInfo| SharedString::from(format!("pick-project-{}-{}", fixture.profile.id, project.path.display()));
    cx.simulate_window_resize(fixture.window, size(px(360.), px(780.)));
    fixture.open_with_the_scripted_agent(api.clone(), cx);
    fixture.tap("new-thread", cx);
    fixture.tap("input-state", cx);
    fixture.type_text("Move this draft", cx);
    let image = gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Png, IMAGE.to_vec());
    let paste = agent_chat_ui::chat::PasteContent(gpui_kit::ClipboardItem::new_image(&image));
    cx.update_window(fixture.window, |_, window, cx| window.dispatch_action(Box::new(paste), cx)).unwrap();
    fixture.wait("attachment-x-0", false, cx);
    let owner = ChatOwner::Project(api.path.clone());
    let shown = |cx: &mut TestAppContext| fixture.phone.read_with(cx, |phone, cx| {
        phone.fleet().read(cx).chats().borrow().shown(&fixture.profile.id, &api.dir.to_string_lossy(), &owner)
    });
    let original = shown(cx).unwrap();
    fixture.tap("thread-project", cx);
    fixture.check_sheet_header("Choose project", cx);
    fixture.wait(row(&web), false, cx);
    cx.update_window(fixture.window, |_, window, _| {
        let sheet = window.find("sheet-content").bounds();
        assert_eq!(sheet.bottom(), window.viewport_size().height);
        assert_eq!(window.find(row(&api)).selected(), Some(true));
        assert_eq!(window.find(row(&web)).selected(), Some(false));
        assert!(window.find(row(&web)).bounds().size.height >= px(44.));
        let button = window.find("thread-project").bounds();
        assert!(button.left() >= px(0.) && button.right() <= px(360.));
    }).unwrap();
    fixture.tap(fixture.of_machine("pick-machine-{id}"), cx);
    fixture.wait(row(&web), true, cx);
    fixture.tap("project-picker-search", cx);
    fixture.type_text("WEB", cx);
    fixture.wait(row(&web), false, cx);
    assert!(!fixture.shows(&row(&api).into(), cx));
    fixture.tap(row(&web), cx);
    fixture.wait("sheet-content", true, cx);
    fixture.wait("thread-project", false, cx);
    assert!(matches!(fixture.last(cx), Some(Place::Project { project, .. }) if project.path == web.path));
    fixture.wait("attachment-x-0", false, cx);
    fixture.wait_until("the old draft closed", || {
        fixture.threads_in(&api.dir.to_string_lossy()).iter().any(|thread| {
            thread.id == original && thread.active_at_ms == Some(0) && thread.draft_text().is_none()
        })
    }, cx);
    assert_eq!(shown(cx), None);
    let dir = web.dir.to_string_lossy();
    fixture.wait_until("the message followed the project", || {
        fixture.threads_in(&dir).iter().any(|thread| thread.draft_text() == Some("Move this draft"))
    }, cx);
    fixture.tap("send", cx);
    fixture.wait("thread-project", true, cx);
    fixture.wait_until("the message reached the chosen project", || fixture.threads_in(&dir).iter().any(|thread| thread.is_started()), cx);
    assert!(fixture.back(cx));
    fixture.wait("new-thread", false, cx);
    assert!(fixture.back(cx));
    fixture.wait("chat-back", true, cx);
    assert!(fixture.last(cx).is_none());
}

#[gpui_kit::test]
fn the_project_picker_keeps_the_draft_when_workspace_setup_is_cancelled(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let notes = fixture.runtime.block_on(async { fixture.machine.connect().await.unwrap().0.call(calls::open_project(fixture.machine.home().join("notes"))).await.unwrap() });
    let row = SharedString::from(format!("pick-project-{}-{}", fixture.profile.id, notes.path.display()));
    fixture.open_scripted_draft(api.clone(), "Keep this draft", cx);
    fixture.tap("thread-project", cx);
    fixture.tap(row.clone(), cx);
    fixture.wait("form-choice-workspace-sandbox", false, cx);
    assert!(fixture.back(cx));
    fixture.wait("thread-project", false, cx);
    assert!(matches!(fixture.last(cx), Some(Place::Project { project, .. }) if project.path == api.path));
    assert!(fixture.threads_in(&notes.dir.to_string_lossy()).is_empty());
    fixture.tap("thread-project", cx);
    fixture.tap(row, cx);
    fixture.tap("thread-form-submit", cx);
    fixture.wait("thread-project", false, cx);
    fixture.wait_until("the draft moved after setup", || {
        fixture.threads_in(&notes.dir.to_string_lossy()).iter().any(|thread| thread.draft_text() == Some("Keep this draft"))
    }, cx);
}

#[gpui_kit::test]
fn the_project_picker_distinguishes_the_same_path_on_two_machines(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut second = fixture.profile.clone();
    second.id = new_id();
    second.name = "Second".into();
    fixture.phone.update(cx, |phone, cx| phone.fleet.update(cx, |fleet, cx| fleet.put(second.clone(), cx).unwrap()));
    let api = fixture.the_project_named(PROJECT);
    let row = |machine: &str| SharedString::from(format!("pick-project-{machine}-{}", api.path.display()));
    fixture.open_scripted_draft(api.clone(), "Switch machines", cx);
    fixture.tap("thread-project", cx);
    fixture.tap(row(&fixture.profile.id), cx);
    fixture.wait("sheet-content", true, cx);
    fixture.tap("thread-project", cx);
    fixture.check_sheet_header("Choose project", cx);
    assert!(fixture.back(cx));
    fixture.wait("sheet-content", true, cx);
    assert!(fixture.shows(&"thread-project".into(), cx));
    fixture.tap("thread-project", cx);
    fixture.tap("project-picker-search", cx);
    fixture.type_text("second", cx);
    fixture.wait(row(&second.id), false, cx);
    assert!(!fixture.shows(&row(&fixture.profile.id).into(), cx));
    fixture.tap(row(&second.id), cx);
    fixture.wait("thread-project", false, cx);
    assert!(matches!(fixture.last(cx), Some(Place::Project { machine, project }) if machine == second.id && project.path == api.path));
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

/// A revert sent just before a draft moved must fail on the machine, even when
/// the phone has not received the new workspace yet.
#[gpui_kit::test]
fn a_revert_in_flight_cannot_follow_a_draft_to_another_worktree(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let (dir, other) = new_git_draft(&fixture, cx);
    let draft = fixture.threads_in(&dir).into_iter().find(|thread| thread.checkout_origin.is_some()).unwrap();
    let file = std::path::Path::new(&dir).join("src/session.rs");
    let before = std::fs::read(&file).unwrap();
    fixture.tap(destination("changes"), cx);
    fixture.wait("change-0", false, cx);
    let gate = fixture.machine.hold_next("revert_git_changes");
    fixture.long_press("change-0", cx);
    fixture.tap_label("Revert", cx);
    fixture.tap_label("Revert", cx);
    fixture.wait_until("the pending revert", || fixture.machine.received_held("revert_git_changes"), cx);
    let reads = fixture.machine.calls("get_git_changes in a thread");
    let destination = WorkIn::Existing { path: other.to_string_lossy().into_owned() };
    fixture.runtime.block_on(fixture.machine.host().move_thread(draft.id, draft.workspace_revision, destination)).unwrap();
    gate.notify_one();
    fixture.wait_until("the new workspace read", || fixture.machine.calls("get_git_changes in a thread") > reads, cx);
    assert_eq!(fixture.machine.calls("revert_git_changes"), 0);
    assert_eq!(std::fs::read(file).unwrap(), before);
}

#[gpui_kit::test]
fn the_phone_shows_workspace_choices_as_pages_of_one_bottom_sheet(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let fixture = Fixture::for_navigation(cx);
    new_git_draft(&fixture, cx);
    cx.simulate_window_resize(fixture.window, size(px(360.), px(780.)));
    fixture.wait_for_badge(cx);
    fixture.finish_page_entrance(cx);
    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        let branch = window.find("thread-destination");
        assert_eq!(branch.label(), Some("main"));
        let center = branch.bounds().center().scale(window.scale_factor());
        let palette = agent_chat_ui::theme::Palette::of(cx);
        let row_color = palette.background.blend(palette.page.opacity(0.15));
        let quads = window.painted_quads();
        // GPUI can paint the rectangular interior separately from the rounded top edge.
        let row = quads.iter().find(|q| {
            q.bounds.contains(&center) && q.bounds.size.width.0 == 360. * window.scale_factor()
                && q.background == row_color.into() && q.corner_radii.top_left.0 > 0.
        }).expect("rounded top edge of the full-width branch row");
        let corners = row.corner_radii;
        assert_eq!(corners.top_left.0, f32::from(code_code_touch_kit::SHEET_RADIUS) * window.scale_factor());
        assert_eq!(corners.top_right, corners.top_left);
        assert_eq!(corners.bottom_left.0, 0.);
        assert_eq!(corners.bottom_right.0, 0.);
    }).unwrap();
    fixture.tap("thread-destination", cx);
    fixture.wait("work-in-branch", false, cx);
    cx.executor().advance_clock(Duration::from_millis(200));
    let check_page = |id: &'static str, cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            let sheet = window.find("sheet-content").bounds();
            assert_eq!(sheet.bottom(), window.viewport_size().height);
            assert_eq!(sheet.size.width, window.viewport_size().width);
            let row = window.find(id).bounds();
            assert!(row.top() >= sheet.top() && row.bottom() <= sheet.bottom(), "{id}: {row:?} in {sheet:?}");
            assert!(row.size.height >= px(44.));
        }).unwrap();
    };
    fixture.check_sheet_header("Work in", cx);
    check_page("work-in-local", cx);
    check_page("work-in-branch", cx);
    cx.update_window(fixture.window, |_, window, _| {
        let subtitle = window.find("sheet-subtitle").bounds().size.height;
        for id in ["work-in-worktree-detail", "work-in-branch-detail"] {
            let detail = window.find(id).bounds();
            assert_eq!(detail.size.height, subtitle, "{id} should match the header subtitle");
        }
        let copy = window.find("work-in-local-copy-0").bounds();
        assert!(copy.size.width >= px(44.) && copy.size.height >= px(44.));
    }).unwrap();
    fixture.tap("work-in-local-copy-0", cx);
    assert!(fixture.shows(&"work-in-branch".into(), cx), "copying must keep the menu open");
    fixture.tap("work-in-branch", cx);
    fixture.wait("work-in-branch-0", false, cx);
    fixture.check_sheet_header("Branch", cx);
    check_page("work-in-branch-0", cx);
    assert!(!fixture.shows(&"work-in-local".into(), cx));
    assert!(fixture.back(cx));
    check_page("work-in-worktree", cx);
    fixture.tap("work-in-worktree", cx);
    fixture.wait("work-in-existing-0", false, cx);
    fixture.check_sheet_header("Worktree", cx);
    check_page("work-in-existing-0", cx);
    fixture.tap("work-in-back", cx);
    check_page("work-in-local", cx);
    assert!(fixture.back(cx));
    fixture.wait("sheet-content", true, cx);
    assert!(fixture.shows(&"thread-destination".into(), cx));
}

/// A new thread of a Git project starts at once in the project's checkout, its
/// commit pinned; until its first message the menu on its title's row moves it
/// to a worktree of the repository made before and back; once sent one, it stays.
#[gpui_kit::test]
fn a_new_thread_moves_between_checkouts_until_its_first_message(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let (dir, other) = new_git_draft(&fixture, cx);
    let pinned = || fixture.threads_in(&dir).into_iter().find(|thread| thread.checkout_origin.is_some());
    fixture.tap("thread-destination", cx);
    fixture.tap("work-in-worktree", cx);
    fixture.tap("work-in-existing-0", cx);
    fixture.wait_until("the thread in the worktree", || pinned().is_some_and(|thread| matches!(&thread.workspace, ThreadWorkspace::Worktree { path, .. } if std::fs::canonicalize(path).unwrap() == std::fs::canonicalize(&other).unwrap())), cx);
    fixture.tap("thread-destination", cx);
    fixture.tap("work-in-branch", cx);
    fixture.tap("work-in-branch-0", cx);
    fixture.wait_until("the worktree switched to feature", || pinned().is_some_and(|thread| thread.workspace.branch() == Some("feature")), cx);
    assert_eq!(std::fs::read_to_string(std::path::Path::new(&dir).join(".git/HEAD")).unwrap().trim(), "ref: refs/heads/main");
    fixture.tap("thread-destination", cx);
    fixture.tap("work-in-local", cx);
    fixture.wait_until("the thread back in the checkout", || pinned().is_some_and(|thread| thread.workspace == ThreadWorkspace::Local), cx);
    fixture.tap("input-state", cx);
    fixture.type_text("Look around", cx);
    fixture.tap("send", cx);
    fixture.wait_until("the thread sent its first message", || pinned().is_some_and(|thread| thread.started_at_ms.is_some()), cx);

    let thread = pinned().unwrap();
    assert_eq!(thread.cwd, dir, "the thread works elsewhere than its project's checkout");
    let moved = fixture.runtime.block_on(fixture.machine.host().move_thread(thread.id, thread.workspace_revision, WorkIn::NewWorktree { branch: None }));
    assert!(moved.is_err(), "a thread that started moved");
}

/// Run Git with `args` in `dir`.
fn git(dir: &std::path::Path, args: &[&str]) {
    let status = std::process::Command::new("git").arg("-C").arg(dir).args(args).status().unwrap();
    assert!(status.success(), "git {args:?} failed");
}

/// The badge of the changes is of the workspace the pages show: shown another
/// thread's, the badge of the one before goes until the new one's count is in.
#[gpui_kit::test]
fn the_changes_badge_waits_for_the_count_of_the_thread_shown(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let conversation = fixture.conversation();
    let api = fixture.the_project_named(PROJECT);
    let binding = IdeBinding {
        project_path: api.path.to_string_lossy().into_owned(),
        project_kind: api.kind.clone(),
        choice: LOCAL_CHOICE.to_owned(),
        provisioning: REUSE_ORIGINAL.to_owned(),
        settings: None,
        label: None,
        files: true,
        request_id: "bound".to_owned(),
        made_as: None,
    };
    let dir = api.dir.to_string_lossy().into_owned();
    let bound = fixture.runtime.block_on(fixture.machine.host().draft_thread(dir, Some(binding), "Look around")).unwrap();
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project: api }, cx);
    fixture.tap(conversation.clone(), cx);
    fixture.tap(destination("explorer"), cx);
    fixture.wait_for_badge(cx);

    let held = fixture.machine.hold_next("get_git_changes");
    fixture.tap(destination("chat"), cx);
    fixture.tap("chat-back", cx);
    fixture.tap(SharedString::from(format!("thread-{bound}")), cx);
    fixture.tap(destination("explorer"), cx);
    fixture.wait(destination("explorer"), false, cx);
    assert!(!fixture.has_badge(cx), "the badge of the thread shown before stayed");
    fixture.wait_until("the second thread's request", || fixture.machine.received_held("get_git_changes"), cx);

    // Return to the first thread before the other count arrives.
    let returning = fixture.machine.hold_next("get_git_changes");
    fixture.tap(destination("chat"), cx);
    fixture.tap("chat-back", cx);
    fixture.tap(conversation, cx);
    fixture.tap(destination("explorer"), cx);
    held.notify_one();
    fixture.wait_until("the first thread's new request", || fixture.machine.received_held("get_git_changes"), cx);
    assert!(!fixture.has_badge(cx), "the late count of the second thread appeared");
    returning.notify_one();
    fixture.wait_for_badge(cx);
}

/// A thread's row in the list says how many files it changed where it works.
#[gpui_kit::test]
fn a_thread_s_row_counts_the_files_it_changed(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let thread = fixture.runtime.block_on(Watcher::of(fixture.machine.host())).thread_id().clone();
    let api = fixture.the_project_named(PROJECT);
    let init = std::process::Command::new("git").arg("-C").arg(&api.dir).args(["init", "-q"]).status().unwrap();
    assert!(init.success());
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project: api }, cx);
    fixture.wait(SharedString::from(format!("thread-changes-{thread}")), false, cx);
}

/// The Search button seeks as the keyboard's Search key does.
#[gpui_kit::test]
fn the_search_button_finds_the_lines(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.open_page("explorer", cx);
    fixture.tap_label("Search in project files", cx);
    fixture.type_text("LAST_USED", cx);
    fixture.tap("search-go", cx);
    fixture.wait("found-0-0", false, cx);
    assert_eq!(fixture.machine.calls("search_files"), 1);
    fixture.tap("refresh-explorer", cx);
    fixture.wait("found-0-0", false, cx);
    assert_eq!(fixture.machine.calls("search_files"), 2);
    fixture.tap("clean", cx);
    fixture.wait("explorer-src", false, cx);
    assert!(!fixture.shows(&"found-0-0".into(), cx));
}

/// The platform's keyboard hears what the focused field is for: a search, a
/// line, and the chat's lines.
#[gpui_kit::test]
fn the_keyboard_follows_what_the_focused_field_is_for(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.open_page("explorer", cx);
    fixture.tap_label("Search in project files", cx);
    assert_eq!(fixture.keyboard(cx).input_action, TextInputAction::Search);
    fixture.tap(destination("changes"), cx);
    fixture.tap_label("Filter changes", cx);
    assert_eq!(fixture.keyboard(cx).input_action, TextInputAction::Done);
    fixture.tap(destination("chat"), cx);
    fixture.tap("input-state", cx);
    assert_eq!(fixture.keyboard(cx).input_action, TextInputAction::Enter);
}

/// Two machines of the same name are told apart by what goes to their hosts.
#[gpui_kit::test]
fn machines_of_the_same_name_are_routed_apart(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let twin = Profile { id: new_id(), ..fixture.profile.clone() };
    let routes = fixture.phone.update(cx, |phone, cx| {
        phone.fleet().update(cx, |fleet, cx| {
            fleet.put(twin.clone(), cx).unwrap();
            [&fixture.profile.id, &twin.id].map(|id| fleet.machine(id, cx).unwrap().read(cx).place().route().map(str::to_owned))
        })
    });
    assert_eq!(routes, [Some(fixture.profile.id.clone()), Some(twin.id.clone())]);
}

/// A machine whose code-code gives no versions to revert by gets no revert
/// from the phone, which says why and keeps showing the change.
#[gpui_kit::test]
fn a_machine_without_revert_versions_gets_no_revert(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    fixture.machine.omit_versions();
    let api = fixture.the_project_named(PROJECT);
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project: api }, cx);
    fixture.open_page("changes", cx);
    fixture.long_press("change-0", cx);
    fixture.tap_label("Revert", cx);
    fixture.wait("changes-error", false, cx);
    fixture.settle(cx);
    assert_eq!(fixture.machine.calls("revert_git_changes"), 0);
    assert!(fixture.shows(&"change-0".into(), cx));
}

impl Fixture {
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
        self.phone.read_with(cx, |phone, _| phone.drawer.open)
    }
}

impl Fixture {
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

#[gpui_kit::test]
fn back_to_threads_keeps_the_list_position_and_ignores_chat_momentum(cx: &mut TestAppContext) {
    use TouchPhase::{Started, Moved, Ended};

    let fixture = Fixture::scrolled_threads(cx);
    fixture.finish_page_entrance(cx);
    let scrolled = fixture.thread_list_top(cx);
    let place = fixture.last(cx).unwrap();
    let thread = fixture.runtime.block_on(Watcher::of(fixture.machine.host())).thread_id().clone();
    cx.update_window(fixture.window, |_, window, cx| {
        fixture.phone.update(cx, |phone, cx| phone.show_thread(place, thread, window, cx));
    }).unwrap();
    fixture.wait("model-picker", false, cx);
    fixture.scroll(Started, 0., cx);
    fixture.scroll(Moved, -60., cx);
    fixture.scroll(Ended, 0., cx);
    assert!(fixture.back(cx));
    fixture.wait("new-thread", false, cx);
    fixture.finish_page_entrance(cx);
    let returned = fixture.thread_list_top(cx);
    assert_eq!(returned, scrolled, "Back lost the list position");
    for phase in [Moved, Moved, Ended] {
        fixture.scroll(phase, -160., cx);
        assert_eq!(fixture.thread_list_top(cx), returned, "chat momentum moved the list");
    }
    fixture.pan(180., 0., -32., Ended, cx);
    assert!(fixture.thread_list_top(cx) < scrolled, "a fresh swipe must work immediately");
}

#[gpui_kit::test]
fn back_from_another_screen_drops_its_momentum(cx: &mut TestAppContext) {
    use TouchPhase::{Started, Moved, Ended};
    let fixture = Fixture::scrolled_threads(cx);
    fixture.ask(Ask::AddMachine, cx);
    fixture.wait("add", false, cx);
    fixture.scroll(Started, 0., cx);
    fixture.scroll(Moved, -60., cx);
    fixture.scroll(Ended, 0., cx);
    assert!(fixture.back(cx));
    fixture.wait("new-thread", false, cx);
    fixture.finish_page_entrance(cx);
    let returned = fixture.thread_list_top(cx);
    fixture.scroll(Moved, -120., cx);
    assert_eq!(fixture.thread_list_top(cx), returned);
    fixture.pan(180., 0., -32., Ended, cx);
    assert!(fixture.thread_list_top(cx) < returned);
}

#[gpui_kit::test]
fn dismissing_a_bottom_sheet_keeps_its_momentum_off_the_thread_list(cx: &mut TestAppContext) {
    use gpui_kit::{ScrollDelta, ScrollEvent, ScrollSource, point, px};
    use TouchPhase::{Started, Moved, Ended};
    let fixture = Fixture::scrolled_threads(cx);
    let scrolled = fixture.thread_list_top(cx);

    cx.update_window(fixture.window, |_, window, cx| {
        let header = code_code_touch_kit::SheetHeader::new("Test", gpui_kit::assets::IconName::List);
        let items = (0..4).map(|i| gpui_kit::component::menu::PopupMenuItem::new(format!("Entry {i}"))).collect();
        code_code_touch_kit::open_menu(header, items, |_| {}, window, cx);
    }).unwrap();
    fixture.wait("sheet-content", false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.touch(Started, 180., 250., cx);
    fixture.touch(Moved, 180., 350., cx);
    assert_eq!(fixture.thread_list_top(cx), scrolled, "dragging the sheet moved the list");
    fixture.touch(Ended, 180., 350., cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.wait("sheet-content", true, cx);
    // GPUI sends the fling at the original touch position after finger-up.
    for phase in [Moved, Ended] {
        cx.update_window(fixture.window, |_, window, cx| {
            window.dispatch_event(PlatformInput::Scroll(ScrollEvent {
                position: point(px(180.), px(250.)),
                delta: ScrollDelta::Pixels(point(px(0.), px(16.))),
                modifiers: Modifiers::none(),
                touch_phase: phase,
                source: ScrollSource::Touch,
            }), cx);
        }).unwrap();
        assert_eq!(fixture.thread_list_top(cx), scrolled, "the dismissed sheet's momentum moved the list");
    }
    fixture.pan(180., 0., 32., Ended, cx);
    assert!(fixture.thread_list_top(cx) > scrolled, "a new touch must scroll the list immediately");
}

#[gpui_kit::test]
fn sideways_swipes_and_drawer_momentum_leave_the_thread_list_in_place(cx: &mut TestAppContext) {
    use gpui_kit::{ScrollDelta, ScrollEvent, ScrollSource, point, px};
    let fixture = Fixture::scrolled_threads(cx);
    let scrolled = fixture.thread_list_top(cx);
    fixture.pan(200., -24., 2., TouchPhase::Ended, cx);
    assert_eq!(fixture.thread_list_top(cx), scrolled, "sideways swipe on the list");
    fixture.pan(180., 24., -2., TouchPhase::Ended, cx);
    assert_eq!(fixture.thread_list_top(cx), scrolled);

    fixture.pan(8., 200., 0., TouchPhase::Ended, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    assert!(fixture.drawer_open(cx));
    fixture.pan(260., -200., 0., TouchPhase::Ended, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    assert!(!fixture.drawer_open(cx));
    // GPUI continues the fling at the release point after the sheet is gone.
    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        window.dispatch_event(PlatformInput::Scroll(ScrollEvent {
            position: point(px(60.), px(250.)),
            delta: ScrollDelta::Pixels(point(px(-40.), px(0.))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Touch,
        }), cx);
    }).unwrap();
    assert_eq!(fixture.thread_list_top(cx), scrolled, "closing the drawer moved the list");
}

#[gpui_kit::test]
fn the_drawer_tracks_the_finger_before_release_and_settles_from_that_position(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    use TouchPhase::{Started, Moved, Ended, Cancelled};

    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    cx.simulate_window_resize(fixture.window, size(px(360.), px(780.)));
    cx.run_until_parked();
    let edge = |cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("thread-drawer-panel").map(|panel| {
                assert_eq!(panel.bounds().size.width, px(304.));
                panel.bounds().right()
            })
        }).unwrap()
    };
    fixture.touch(Started, 8., 250., cx);
    for x in [80., 188., 100.] {
        fixture.touch(Moved, x, 250., cx);
        assert_eq!(edge(cx), Some(px(x - 8.)));
    }
    // A pause removes any fling. Below halfway the panel returns to closed.
    cx.executor().advance_clock(Duration::from_millis(200));
    fixture.touch(Ended, 100., 250., cx);
    assert_eq!(edge(cx), Some(px(92.)));
    cx.executor().advance_clock(Duration::from_secs(1));
    assert_eq!(edge(cx), None);

    fixture.touch(Started, 8., 250., cx);
    fixture.touch(Moved, 208., 250., cx);
    assert_eq!(edge(cx), Some(px(200.)));
    fixture.touch(Ended, 208., 250., cx);
    assert_eq!(edge(cx), Some(px(200.)));
    cx.executor().advance_clock(Duration::from_millis(40));
    let mid = edge(cx).unwrap();
    assert!(mid > px(200.) && mid < px(304.), "settling at {mid:?}");
    cx.executor().advance_clock(Duration::from_secs(1));
    assert_eq!(edge(cx), Some(px(304.)));

    fixture.touch(Started, 240., 250., cx);
    fixture.touch(Moved, 40., 250., cx);
    assert_eq!(edge(cx), Some(px(104.)));
    fixture.touch(Cancelled, 40., 250., cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    assert_eq!(edge(cx), Some(px(304.)));
    // Take hold of the closing sheet away from the screen edge. Reversing
    // the drag must still work once the panel has passed the starting point.
    fixture.touch(Started, 330., 250., cx);
    fixture.touch(Ended, 330., 250., cx);
    assert!(!fixture.drawer_open(cx), "the scrim dismisses the drawer");
    assert_eq!(edge(cx), Some(px(304.)));
    cx.executor().advance_clock(Duration::from_millis(32));
    let closing = edge(cx).unwrap();
    assert!(closing > px(100.) && closing < px(304.));
    let start = f32::from(closing) - 10.;
    fixture.touch(Started, start, 250., cx);
    fixture.touch(Moved, start - 40., 250., cx);
    assert_eq!(edge(cx), Some(closing - px(40.)));
    fixture.touch(Moved, 300., 250., cx);
    fixture.touch(Ended, 300., 250., cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    assert_eq!(edge(cx), Some(px(304.)));
    fixture.pan(180., 0., -80., TouchPhase::Ended, cx);
    assert_eq!(edge(cx), Some(px(304.)), "vertical scrolling leaves the drawer alone");
    fixture.touch(Started, 330., 250., cx);
    fixture.touch(Ended, 330., 250., cx);
    assert!(!fixture.drawer_open(cx), "a tap on the scrim can also stop momentum");
}

#[gpui_kit::test]
fn the_drawer_only_opens_on_an_inward_edge_pan_and_back_leaves_the_screen_alone(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    fixture.tap("add-machine", cx);
    fixture.wait("add", false, cx);
    for (x, dx, dy, end) in [
        (90., 100., 0., TouchPhase::Ended),
        (8., 10., 100., TouchPhase::Ended),
        (8., 22., 0., TouchPhase::Ended),
        (8., 100., 0., TouchPhase::Cancelled),
    ] {
        fixture.pan(x, dx, dy, end, cx);
        assert!(!fixture.drawer_open(cx));
    }
    fixture.pan(8., 100., 0., TouchPhase::Ended, cx);
    assert!(fixture.drawer_open(cx));
    assert!(fixture.back(cx));
    assert!(!fixture.drawer_open(cx));
    assert!(fixture.shows(&"add".into(), cx));
    fixture.pan(8., 100., 0., TouchPhase::Ended, cx);
    assert!(fixture.drawer_open(cx));
    fixture.pan(200., -100., 0., TouchPhase::Ended, cx);
    assert!(!fixture.drawer_open(cx));
}

#[gpui_kit::test]
fn the_drawer_switches_between_a_plain_list_and_project_or_machine_headings(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};

    let fixture = Fixture::for_navigation(cx);
    let dir = fixture.the_project_named(PROJECT).dir;
    git(&dir, &["init", "-q", "-b", "main"]);
    git(&dir, &["add", "-A"]);
    git(&dir, &["-c", "user.name=Phone", "-c", "user.email=phone@example.com", "commit", "-q", "--allow-empty", "-m", "Start"]);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some()));
    let key = SharedString::from(format!("{}/{}", fixture.profile.id, watcher.thread_id()));
    let row = ElementId::NamedChild(ElementId::from("active-threads").into(), key.clone());
    let close_id = ElementId::NamedChild(ElementId::from("drawer-close-thread").into(), key);
    fixture.pan(8., 100., 0., TouchPhase::Ended, cx);
    fixture.wait(row.clone(), false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    let wait_for_git = |expected: &str, cx: &mut TestAppContext| {
        let deadline = Instant::now() + PATIENCE;
        loop {
            cx.run_until_parked();
            let description = cx.update_window(fixture.window, |_, window, cx| {
                window.render_frame(cx);
                window.find(row.clone()).description().map(str::to_owned)
            }).unwrap();
            if description.as_deref() == Some(expected) {
                break;
            }
            assert!(Instant::now() < deadline, "expected {expected}, got {description:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    wait_for_git("Approve, main, 0 files changed", cx);
    // Hosts predating branch reporting still supply the project's branch and a zero count.
    fixture.phone.update(cx, |phone, cx| {
        phone.drawer.omit_host_branches();
        cx.notify();
    });
    wait_for_git("Approve, main, 0 files changed", cx);
    let branch = "feature/a-long-branch-name-that-cannot-fit-on-a-phone";
    git(&dir, &["switch", "-q", "-c", branch]);
    std::fs::write(dir.join("untracked.txt"), "new").unwrap();
    cx.executor().advance_clock(Duration::from_secs(6));
    let expected = format!("Approve, {branch}, 1 file changed");
    wait_for_git(&expected, cx);
    let header = ElementId::from(("thread-section", 0usize));
    assert!(!fixture.shows(&header, cx));
    for width in [320., 360.] {
        cx.simulate_window_resize(fixture.window, size(px(width), px(780.)));
        cx.run_until_parked();
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            let thread = window.find(row.clone()).bounds();
            let title = window.find(("drawer-title", 0usize)).bounds();
            let branch = window.find(("drawer-branch", 0usize)).bounds();
            let changes = window.find(("drawer-changes", 0usize)).bounds();
            let close = window.find(close_id.clone()).bounds();
            assert!(title.bottom() <= branch.top() && branch.left() == title.left());
            assert!(branch.size.width > px(0.) && branch.right() <= changes.left());
            assert!(changes.size.width < px(48.), "only the icon and a single digit");
            assert!(changes.right() <= thread.right() && changes.bottom() <= thread.bottom());
            // The header has a 12px inset and the list has an 8px inset.
            assert_eq!(close.size, size(px(44.), px(44.)));
            assert!(thread.right() <= close.left() && close.bottom() <= thread.bottom());
            let mut edge = close.right() - px(4.);
            for id in ["threads-machine", "threads-project", "threads-list"] {
                let button = window.find(id).bounds();
                assert_eq!(button.size, size(px(44.), px(44.)), "{id}");
                assert_eq!(button.right(), edge, "{id}");
                assert!(button.left() >= thread.left() && button.bottom() <= thread.top());
                edge = button.left() - px(3.);
            }
        }).unwrap();
    }
    const MODES: [(&str, &str); 3] = [("threads-list", "List all active threads"), ("threads-project", "Group by project"), ("threads-machine", "Group by machine")];
    let initial = cx.update_window(fixture.window, |_, window, _| segment_shapes(window, MODES)).unwrap();
    for (mode, label) in [("threads-project", format!("{PROJECT} · Scripted")), ("threads-machine", "Scripted".to_owned())] {
        fixture.tap(mode, cx);
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(segment_shapes(window, MODES), initial);
            let heading = window.find(header.clone());
            assert_eq!(heading.label(), Some(label.as_str()));
            let thread = window.find(row.clone());
            assert!(heading.bounds().bottom() <= thread.bounds().top());
            assert_eq!(thread.description(), Some(expected.as_str()));
        }).unwrap();
    }
    assert!(fixture.back(cx));
    fixture.pan(8., 100., 0., TouchPhase::Ended, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    assert!(fixture.shows(&header, cx));
    fixture.tap("threads-list", cx);
    assert!(!fixture.shows(&header, cx));
    assert!(fixture.shows(&row, cx));
}

#[gpui_kit::test]
fn chat_header_counts_active_threads_across_projects_lead_and_machines_with_the_drawer_closed(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    fixture.wait("request-dismiss", false, cx);
    fixture.tap("request-dismiss", cx);
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.tap(fixture.conversation(), cx);
    fixture.wait("active-threads", false, cx);
    let count = |expected: usize, cx: &mut TestAppContext| {
        let deadline = Instant::now() + PATIENCE;
        let expected = format!("Switch threads ({expected} active)");
        loop {
            cx.run_until_parked();
            let label = cx.update_window(fixture.window, |_, window, cx| {
                window.render_frame(cx);
                window.find("active-threads").label().map(str::to_owned)
            }).unwrap();
            if label.as_deref() == Some(&expected) {
                break;
            }
            assert!(Instant::now() < deadline, "expected {expected}, got {label:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    count(1, cx);
    // Both profiles serve the same thread ID. Only the machine differs.
    let mut second = fixture.profile.clone();
    second.id = new_id();
    second.name = "Second".into();
    fixture.phone.update(cx, |phone, cx| phone.fleet.update(cx, |fleet, cx| fleet.put(second.clone(), cx).unwrap()));
    count(2, cx);
    assert!(!fixture.drawer_open(cx));
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        let button = window.find("active-threads").bounds().scale(window.scale_factor());
        let palette = agent_chat_ui::theme::Palette::of(cx);
        let quads = window.painted_quads();
        assert!(quads.iter().any(|q| button.contains(&q.bounds.center()) && q.background == palette.warning.into()),
            "the selected thread keeps its approval color");
        assert!(!quads.iter().any(|q| {
            button.contains(&q.bounds.center()) && q.border_color == palette.foreground && q.border_widths.left.0 > 0.
        }), "selection must not add a ring around the status dot");
    }).unwrap();
    fixture.phone.update(cx, |phone, cx| phone.fleet.update(cx, |fleet, cx| fleet.forget(&second.id, cx).unwrap()));
    count(1, cx);

    let host = fixture.machine.host();
    let home = fixture.machine.home();
    let notes = fixture.runtime.block_on(async { fixture.machine.connect().await.unwrap().0.call(calls::open_project(home.join("notes"))).await.unwrap() });
    let (desktop, _events) = fixture.runtime.block_on(agent_chat_connect::connect(&host.place(), loft_protocol::ClientKind::LocalUi, "test")).unwrap();
    let current = fixture.runtime.block_on(Watcher::of(host)).thread_id().clone();
    let mut drafts = Vec::new();
    for (dir, total) in [(notes.dir.as_path(), 2), (home, 3)] {
        let thread_id = fixture.runtime.block_on(host.draft_thread(dir.to_string_lossy().into_owned(), None, "Draft")).unwrap();
        drafts.push(thread_id.clone());
        fixture.runtime.block_on(desktop.request(loft_protocol::Request::SetThreadActive {
            thread_id, activity: loft_protocol::ThreadActivity::Open,
        })).unwrap();
        count(total, cx);
    }
    assert!(!fixture.drawer_open(cx));
    fixture.tap("active-threads", cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    let row = |id: &loft_protocol::ThreadId| ElementId::NamedChild(ElementId::from("active-threads").into(), format!("{}/{}", fixture.profile.id, id).into());
    fixture.wait(row(&drafts[1]), false, cx);
    cx.update_window(fixture.window, |_, window, _| {
        let top = |id| window.find(row(id)).bounds().top();
        assert!(top(&current) < top(&drafts[1]), "the selected thread comes first");
        assert!(top(&drafts[1]) < top(&drafts[0]), "the newer Lead thread precedes the older project thread");
    }).unwrap();
    fixture.tap("threads-project", cx);
    fixture.tap("threads-list", cx);
    cx.update_window(fixture.window, |_, window, _| {
        assert!(window.find(row(&drafts[1])).bounds().top() < window.find(row(&drafts[0])).bounds().top());
    }).unwrap();
}

#[gpui_kit::test]
fn the_drawer_opens_a_working_thread_on_another_machine_even_if_collapsed(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut second = fixture.profile.clone();
    second.id = new_id();
    second.name = "Second".into();
    fixture.phone.update(cx, |phone, cx| phone.fleet.update(cx, |fleet, cx| fleet.put(second.clone(), cx).unwrap()));
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    let model = fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some()));
    let approval = SharedString::from(format!("{}-AllowOnce", open_request(model).unwrap()));
    let thread = watcher.thread_id().clone();
    let row = |machine: &str| ElementId::NamedChild(ElementId::from("active-threads").into(), format!("{machine}/{}", thread.0).into());
    // Both machines list the same thread ID. Only the one in the viewer
    // should have a selected background across the whole row.
    let check_selection = |shown: Option<&str>, cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            let selected = agent_chat_ui::theme::Palette::of(cx).selected;
            for machine in [&fixture.profile.id, &second.id] {
                let button = window.find(row(machine));
                let bounds = button.bounds().scale(window.scale_factor());
                let highlighted = window.painted_quads().iter().any(|q| {
                    q.background == selected.into() && q.bounds.contains(&bounds.center()) && q.bounds.right() > bounds.right()
                });
                let expected = shown == Some(machine.as_str());
                assert_eq!(button.selected(), Some(expected));
                assert_eq!(highlighted, expected);
            }
        }).unwrap();
    };
    fixture.wait(SharedString::from(format!("{}-project-0", second.id)), false, cx);
    fixture.tap(SharedString::from(format!("machine-{}", second.id)), cx);
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.wait("chat-back", false, cx);
    fixture.pan(8., 130., 0., TouchPhase::Ended, cx);
    assert!(fixture.drawer_open(cx));
    fixture.wait(row(&fixture.profile.id), false, cx);
    fixture.wait(row(&second.id), false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.tap("threads-machine", cx);
    check_selection(None, cx);
    fixture.tap(row(&second.id), cx);
    assert!(!fixture.drawer_open(cx));
    fixture.wait(approval, false, cx);
    assert!(matches!(fixture.last(cx), Some(Place::Project { machine, project }) if machine == second.id && project.name == PROJECT));
    let reopen = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_secs(1));
        fixture.wait("thread-drawer-panel", true, cx);
        fixture.pan(8., 130., 0., TouchPhase::Ended, cx);
        fixture.wait(row(&second.id), false, cx);
        cx.executor().advance_clock(Duration::from_secs(1));
    };
    reopen(cx);
    check_selection(Some(&second.id), cx);
    fixture.tap("threads-list", cx);
    check_selection(Some(&second.id), cx);
    fixture.tap(row(&fixture.profile.id), cx);
    fixture.wait("model-picker", false, cx);
    reopen(cx);
    check_selection(Some(&fixture.profile.id), cx);
}

#[gpui_kit::test]
fn shared_activity_opens_and_closes_a_draft_across_devices(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let project = fixture.the_project_named(PROJECT);
    let dir = project.dir.to_string_lossy().into_owned();
    let host = fixture.machine.host();
    let id = fixture.runtime.block_on(host.draft_thread(dir.clone(), None, "Shared draft")).unwrap();
    let (desktop, _events) = fixture.runtime.block_on(agent_chat_connect::connect(&host.place(), loft_protocol::ClientKind::LocalUi, "test")).unwrap();
    use loft_protocol::ThreadActivity::{Close, Open};
    let set = |activity| {
        fixture.runtime.block_on(desktop.request(loft_protocol::Request::SetThreadActive { thread_id: id.clone(), activity })).unwrap();
    };
    let row = ElementId::NamedChild(ElementId::from("active-threads").into(), format!("{}/{}", fixture.profile.id, id).into());
    fixture.pan(8., 100., 0., TouchPhase::Ended, cx);
    set(Open);
    fixture.wait(row.clone(), false, cx);
    set(Close);
    fixture.wait(row.clone(), true, cx);
    set(Open);
    fixture.wait(row.clone(), false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.tap(row, cx);
    fixture.wait("model-picker", false, cx);
    set(Close);
    fixture.wait("model-picker", true, cx);
    fixture.settle(cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.tap(SharedString::from(format!("thread-{id}")), cx);
    fixture.wait("model-picker", false, cx);
    fixture.wait_until("the phone reopened the thread", || {
        fixture.threads_in(&dir).iter().any(|t| t.id == id && t.active_at_ms.is_some_and(|at| at > 0))
    }, cx);
}

#[gpui_kit::test]
fn the_drawer_closes_background_and_visible_threads_without_leaving_the_list(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let dir = fixture.the_project_named(PROJECT).dir.to_string_lossy().into_owned();
    let host = fixture.machine.host();
    let id = fixture.runtime.block_on(host.draft_thread(dir.clone(), None, "Close from drawer")).unwrap();
    let (desktop, _events) = fixture.runtime.block_on(agent_chat_connect::connect(&host.place(), loft_protocol::ClientKind::LocalUi, "test")).unwrap();
    fixture.runtime.block_on(desktop.request(loft_protocol::Request::SetThreadActive {
        thread_id: id.clone(), activity: loft_protocol::ThreadActivity::Open,
    })).unwrap();
    let key = |list: &'static str| ElementId::NamedChild(ElementId::from(list).into(), format!("{}/{}", fixture.profile.id, id).into());
    for visible in [false, true] {
        fixture.pan(8., 100., 0., TouchPhase::Ended, cx);
        fixture.wait(key("drawer-close-thread"), false, cx);
        cx.executor().advance_clock(Duration::from_secs(1));
        if visible {
            fixture.tap("threads-project", cx);
        }
        let calls = fixture.machine.calls("OpenChat");
        fixture.tap(key("drawer-close-thread"), cx);
        fixture.wait(key("closed-threads"), false, cx);
        assert!(fixture.drawer_open(cx));
        assert!(!fixture.shows(&key("active-threads"), cx));
        assert!(!fixture.shows(&key("drawer-close-thread"), cx));
        assert_eq!(fixture.machine.calls("OpenChat"), calls);
        assert!(fixture.threads_in(&dir).iter().any(|t| t.id == id && t.active_at_ms == Some(0)));
        if !visible {
            fixture.tap(key("closed-threads"), cx);
            fixture.wait("model-picker", false, cx);
            cx.executor().advance_clock(Duration::from_secs(1));
            fixture.wait("thread-drawer-panel", true, cx);
        }
    }
}

#[gpui_kit::test]
fn the_drawer_pages_searches_and_reopens_closed_threads(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let dir = fixture.the_project_named(PROJECT).dir.to_string_lossy().into_owned();
    let host = fixture.machine.host();
    let (desktop, _events) = fixture.runtime.block_on(agent_chat_connect::connect(&host.place(), loft_protocol::ClientKind::LocalUi, "test")).unwrap();
    let mut ids = Vec::new();
    for index in 0..7 {
        let thread_id = fixture.runtime.block_on(host.draft_thread(dir.clone(), None, &format!("Draft {index}"))).unwrap();
        fixture.runtime.block_on(desktop.request(loft_protocol::Request::SetThreadActive {
            thread_id: thread_id.clone(), activity: loft_protocol::ThreadActivity::Close,
        })).unwrap();
        ids.push(thread_id);
    }
    let row = |index: usize| ElementId::NamedChild(ElementId::from("closed-threads").into(), format!("{}/{}", fixture.profile.id, ids[index]).into());
    fixture.pan(8., 100., 0., TouchPhase::Ended, cx);
    fixture.wait("drawer-load-more", false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    assert!(fixture.shows(&row(6), cx));
    assert!(!fixture.shows(&row(0), cx));
    fixture.tap("drawer-load-more", cx);
    fixture.wait(row(0), false, cx);
    assert!(!fixture.shows(&"drawer-load-more".into(), cx));
    fixture.tap("drawer-search", cx);
    fixture.type_text("DRAFT 0", cx);
    fixture.wait(row(6), true, cx);
    fixture.tap(row(0), cx);
    assert!(!fixture.drawer_open(cx));
    fixture.wait_until("the selected draft reopened on its host", || {
        fixture.threads_in(&dir).iter().any(|t| t.id == ids[0] && t.active_at_ms.is_some_and(|at| at > 0))
    }, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.wait("thread-drawer-panel", true, cx);
    fixture.wait("model-picker", false, cx);
    fixture.pan(8., 100., 0., TouchPhase::Ended, cx);
    fixture.wait(row(6), false, cx);
    assert!(!fixture.shows(&row(0), cx));
}

#[gpui_kit::test]
fn the_drawer_lists_all_active_threads_beyond_the_dot_limit_and_reuses_the_chat(cx: &mut TestAppContext) {
    use loft_protocol::{Request, ThreadActivity};

    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some()));
    let waiting = ElementId::NamedChild(ElementId::from("active-threads").into(), format!("{}/{}", fixture.profile.id, watcher.thread_id()).into());
    fixture.tap("request-dismiss", cx);
    fixture.wait("request-dismiss", true, cx);
    let project = fixture.the_project_named(PROJECT);
    let dir = project.dir.to_string_lossy().into_owned();
    let owner = ChatOwner::Project(project.path.clone());
    let host = fixture.machine.host();
    let (desktop, _events) = fixture.runtime.block_on(agent_chat_connect::connect(&host.place(), loft_protocol::ClientKind::LocalUi, "test")).unwrap();
    let open = |thread_id| {
        fixture.runtime.block_on(desktop.request(Request::SetThreadActive { thread_id, activity: ThreadActivity::Open })).unwrap();
    };
    // Record the order on the host before connecting the project. Importing local
    // activity would replace the drafts' timestamps as each import completes.
    open(watcher.thread_id().clone());
    let mut ids = Vec::new();
    for ix in (0..8).rev() {
        let id = fixture.runtime.block_on(host.draft_thread(dir.clone(), None, &format!("Draft {ix}"))).unwrap();
        if ix < 7 {
            open(id.clone());
        }
        ids.push(id);
    }
    ids.reverse();
    // All seven idle drafts are newer than the approval, but only five get dots.
    let chats = fixture.phone.read_with(cx, |phone, cx| phone.fleet().read(cx).chats().clone());
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project }, cx);
    fixture.wait("chat-back", false, cx);
    let key = |ix: usize| ElementId::NamedChild(ElementId::from("active-threads").into(), format!("{}/{}", fixture.profile.id, ids[ix].0).into());
    fixture.wait(SharedString::from(format!("thread-{}", ids[0])), false, cx);
    fixture.wait_until("both the home watch and project connection", || fixture.machine.calls("OpenChat") >= 2, cx);
    let calls = fixture.machine.calls("OpenChat");
    fixture.pan(8., 100., 0., TouchPhase::Ended, cx);
    fixture.wait(key(6), false, cx);
    assert!(!fixture.shows(&key(7), cx), "the inactive draft is history only");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        let approval = window.find(waiting).bounds().top();
        assert!(window.find(key(4)).bounds().top() < approval);
        assert!(approval < window.find(key(5)).bounds().top(), "the sixth dot must be the sixth row");
    }).unwrap();
    fixture.tap(key(0), cx);
    assert!(!fixture.drawer_open(cx));
    fixture.settle(cx);
    cx.simulate_window_resize(fixture.window, gpui_kit::size(gpui_kit::px(320.), gpui_kit::px(780.)));
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.wait("thread-drawer-panel", true, cx);
    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        let dots = window.find("active-threads").bounds();
        let plus = window.find("new-thread-button").bounds();
        let artifacts = window.find("thread-work").bounds();
        assert!(dots.size.width > plus.size.width);
        assert_eq!(dots.size.height, plus.size.height);
        assert!(dots.right() < plus.left() && plus.right() < artifacts.left());
        assert!(artifacts.right() <= window.viewport_size().width);
        // The selected draft is idle, even though another thread needs approval.
        let button = dots.scale(window.scale_factor());
        let palette = agent_chat_ui::theme::Palette::of(cx);
        let quads = window.painted_quads();
        let first = quads.iter().filter(|q| button.contains(&q.bounds.center()) && q.bounds.size.height < button.size.height)
            .min_by(|a, b| a.bounds.left().0.total_cmp(&b.bounds.left().0)).expect("a hollow idle dot");
        assert!(first.border_widths.left.0 > 0.);
        assert_eq!(first.border_color, palette.muted_foreground);
        assert!(!quads.iter().any(|q| q.bounds.center() == first.bounds.center() && q.bounds.size != first.bounds.size),
            "the selected idle dot has no extra ring");
    }).unwrap();
    fixture.tap("active-threads", cx);
    fixture.wait("thread-drawer-panel", false, cx);
    assert!(fixture.drawer_open(cx));
    assert!(fixture.shows(&key(6), cx));
    assert!(!fixture.shows(&"sheet-content".into(), cx));
    assert!(fixture.back(cx));
    assert!(!fixture.drawer_open(cx));
    assert_eq!(chats.borrow().shown(&fixture.profile.id, &dir, &owner), Some(ids[0].clone()));
    assert_eq!(fixture.machine.calls("OpenChat"), calls);
    assert_eq!(fixture.phone.read_with(cx, |phone, _| phone.screens.len()), 2);
}

#[gpui_kit::test]
fn the_drawer_follows_a_remote_approval_without_opening_a_chat(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some()));
    let row = ElementId::NamedChild(ElementId::from("active-threads").into(), format!("{}/{}", fixture.profile.id, watcher.thread_id()).into());
    fixture.pan(8., 100., 0., TouchPhase::Ended, cx);
    fixture.wait(row.clone(), false, cx);
    fixture.runtime.block_on(watcher.decide(loft_protocol::DecisionKind::Deny));
    fixture.wait(row, true, cx);
    assert!(fixture.drawer_open(cx));
    assert_eq!(fixture.machine.calls("OpenChat"), 1);
    assert!(fixture.back(cx));
    assert!(!fixture.drawer_open(cx));
}

#[gpui_kit::test]
fn notifications_skip_the_visible_chat_until_leaving_it(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.wait("request-allow", false, cx);
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.tap(fixture.conversation(), cx);
    fixture.wait("model-picker", false, cx);
    assert!(!fixture.shows(&"request-open".into(), cx));

    fixture.runtime.block_on(watcher.decide(loft_protocol::DecisionKind::Deny));
    fixture.runtime.block_on(watcher.send("Ask a test question"));
    let model = fixture.runtime.block_on(watcher.until(|m| open_request(m).is_some()));
    let skip = SharedString::from(format!("{}-skip", open_request(model).unwrap()));
    fixture.wait(skip.clone(), false, cx);
    assert!(!fixture.shows(&"request-open".into(), cx));
    fixture.tap(destination("explorer"), cx);
    fixture.wait("request-open", false, cx);
    fixture.tap(destination("chat"), cx);
    fixture.wait(skip, false, cx);
    assert!(!fixture.shows(&"request-open".into(), cx));
    assert!(fixture.back(cx));
    fixture.wait("new-thread", false, cx);
    fixture.wait("request-open", false, cx);
}

#[gpui_kit::test]
fn a_notification_approves_from_another_screen_without_opening_a_chat(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};

    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.tap("add-machine", cx);
    fixture.wait("add", false, cx);
    fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some()));
    fixture.wait("request-allow", false, cx);
    for width in [320., 360.] {
        cx.simulate_window_resize(fixture.window, size(px(width), px(780.)));
        cx.run_until_parked();
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            let banner = window.find("request-open");
            assert!(banner.label().unwrap().contains("git commit"));
            let allow = window.find("request-allow").bounds();
            let session = window.find("request-session").bounds();
            assert!(allow.left() >= px(0.) && session.right() <= px(width) && allow.right() <= session.left(), "{allow:?}, {session:?}");
            assert!(allow.top() >= banner.bounds().bottom() && allow.size.height >= px(44.));
        }).unwrap();
    }
    fixture.tap("request-allow", cx);
    fixture.wait("request-open", true, cx);
    let model = fixture.runtime.block_on(watcher.until(ended));
    assert_eq!(model.requests.last().unwrap().decision, Some(loft_protocol::DecisionKind::AllowOnce));
    assert!(fixture.shows(&"add".into(), cx));
    assert_eq!(fixture.machine.calls("OpenChat"), 1);
}

#[gpui_kit::test]
fn a_question_notification_only_opens_the_thread_and_does_not_answer_it(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.wait("request-allow", false, cx);
    fixture.runtime.block_on(watcher.decide(loft_protocol::DecisionKind::Deny));
    fixture.wait("request-open", true, cx);
    fixture.runtime.block_on(watcher.send("Ask a test question"));
    let model = fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some()));
    let question = open_request(model).unwrap();
    fixture.wait("request-open", false, cx);
    for id in ["request-allow", "request-session"] {
        assert!(!fixture.shows(&id.into(), cx));
    }
    cx.update_window(fixture.window, |_, window, _| {
        assert!(window.find("request-open").label().unwrap().contains("Which branch?"));
    }).unwrap();
    fixture.pan(8., 100., 0., TouchPhase::Ended, cx);
    assert!(fixture.drawer_open(cx));
    fixture.tap("request-open", cx);
    let saved = Chats::load(&fixture.home.path().join("phone")).unwrap();
    assert!(saved.dismissed(&fixture.profile.id, question.as_str()));
    assert!(!fixture.drawer_open(cx));
    fixture.wait(SharedString::from(format!("{question}-skip")), false, cx);
    assert!(!fixture.shows(&"request-open".into(), cx));
    assert!(matches!(fixture.last(cx), Some(Place::Project { machine, project }) if machine == fixture.profile.id && project.name == PROJECT));
}

#[gpui_kit::test]
fn async_codex_question_notifies_after_completion_until_a_message_is_sent(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.wait("request-allow", false, cx);
    fixture.runtime.block_on(watcher.decide(loft_protocol::DecisionKind::Deny));
    fixture.wait("request-open", true, cx);
    fixture.runtime.block_on(watcher.send("Ask then continue"));
    let model = fixture.runtime.block_on(watcher.until(|m| {
        last_said(m) == "Done." && ended(m) && m.thread.status == loft_protocol::ThreadStatus::Idle
    }));
    assert!(model.thread.async_question.is_none());
    fixture.tap("add-machine", cx);
    fixture.runtime.block_on(watcher.send("Ask an async question"));
    let model = fixture.runtime.block_on(watcher.until(|m| ended(m) && m.thread.async_question.is_some()));
    assert!(open_request(model).is_none());
    assert_eq!(last_said(model), "Which branch?\n- main\n- dev");
    fixture.wait("request-open", false, cx);
    assert!(fixture.shows(&"add".into(), cx));
    assert!(!fixture.shows(&"request-allow".into(), cx));
    assert!(!fixture.shows(&"request-session".into(), cx));
    cx.update_window(fixture.window, |_, window, _| {
        assert!(window.find("request-open").label().unwrap().contains("Which branch?"));
    }).unwrap();
    fixture.runtime.block_on(watcher.send("Answer the async question"));
    let model = fixture.runtime.block_on(watcher.until(|m| ended(m) && m.thread.async_question.is_none()));
    assert!(model.thread.async_question.is_none());
    fixture.wait("request-open", true, cx);
    fixture.runtime.block_on(watcher.send("Ask an async question"));
    fixture.wait("request-open", false, cx);
    fixture.tap("request-open", cx);
    fixture.wait("model-picker", false, cx);
    assert!(matches!(fixture.last(cx), Some(Place::Project { project, .. }) if project.name == PROJECT));
    assert!(!fixture.shows(&"request-open".into(), cx));
}

#[gpui_kit::test]
fn notification_expires_after_five_seconds_without_moving_content(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.wait("request-open", false, cx);
    let request = open_request(fixture.runtime.block_on(watcher.until(|m| open_request(m).is_some()))).unwrap();
    let bounds = |cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, _| {
        window.find("add-machine").bounds()
    }).unwrap();
    cx.executor().advance_clock(Duration::from_secs(4));
    assert!(fixture.shows(&"request-open".into(), cx));
    let before = bounds(cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.wait("request-open", true, cx);
    assert_eq!(before, bounds(cx));
    let saved = Chats::load(&fixture.home.path().join("phone")).unwrap();
    assert!(saved.dismissed(&fixture.profile.id, request.as_str()));
    fixture.runtime.block_on(watcher.decide(loft_protocol::DecisionKind::Deny));
}

#[gpui_kit::test]
fn dismissing_a_notification_keeps_the_request_open_in_the_chat(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.wait("request-session", false, cx);
    fixture.tap("request-dismiss", cx);
    fixture.wait("request-open", true, cx);
    fixture.runtime.block_on(watcher.decide(loft_protocol::DecisionKind::Deny));
    assert_eq!(fixture.machine.calls("OpenChat"), 1);
}

#[gpui_kit::test]
fn swiping_up_on_a_notification_moves_only_that_banner_and_never_approves(cx: &mut TestAppContext) {
    use TouchPhase::{Cancelled, Ended, Moved, Started};
    use gpui_kit::px;

    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.wait("request-allow", false, cx);
    fixture.pan(8., 100., 0., TouchPhase::Ended, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    let button = |cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        window.find("request-allow").bounds().center()
    }).unwrap();
    let start = button(cx);
    let (x, y) = (f32::from(start.x), f32::from(start.y));
    for (dx, dy, end) in [(0., -40., Cancelled), (0., -14., Ended), (0., 40., Ended), (60., -4., Ended)] {
        fixture.touch(Started, x, y, cx);
        fixture.touch(Moved, x + dx, y + dy, cx);
        fixture.touch(end, x + dx, y + dy, cx);
        cx.executor().advance_clock(Duration::from_millis(500));
        assert_eq!(button(cx), start);
    }
    fixture.touch(Started, x, y, cx);
    for distance in [18., 48., 34.] {
        fixture.touch(Moved, x, y - distance, cx);
        assert_eq!(button(cx).y, start.y - px(distance));
    }
    fixture.touch(Ended, x, y - 34., cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.wait("request-open", true, cx);
    assert!(fixture.drawer_open(cx));
    let request = open_request(fixture.runtime.block_on(watcher.until(|m| open_request(m).is_some()))).unwrap();
    let saved = Chats::load(&fixture.home.path().join("phone")).unwrap();
    assert!(saved.dismissed(&fixture.profile.id, request.as_str()));
    fixture.runtime.block_on(watcher.decide(loft_protocol::DecisionKind::Deny));
    assert_eq!(fixture.machine.calls("OpenChat"), 1);
}

#[gpui_kit::test]
fn notification_queue_distinguishes_the_same_request_id_on_two_machines(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut second = fixture.profile.clone();
    second.id = new_id();
    second.name = "Second".into();
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    let model = fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some()));
    let approval = SharedString::from(format!("{}-AllowOnce", open_request(model).unwrap()));
    fixture.wait("request-open", false, cx);
    fixture.phone.update(cx, |phone, cx| phone.fleet.update(cx, |fleet, cx| fleet.put(second.clone(), cx).unwrap()));
    let deadline = Instant::now() + PATIENCE;
    while fixture.phone.read_with(cx, |phone, _| phone.notices.len()) != 2 {
        assert!(Instant::now() < deadline, "missing second notification");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.tap(fixture.conversation(), cx);
    fixture.wait(approval.clone(), false, cx);
    cx.update_window(fixture.window, |_, window, _| {
        let banner = window.find("request-open");
        let label = banner.label().unwrap();
        assert!(label.contains("Second") && !label.contains("1/2"), "{label}");
    }).unwrap();
    assert!(fixture.back(cx));
    fixture.wait("new-thread", false, cx);
    let start = cx.update_window(fixture.window, |_, window, _| window.find("request-open").bounds().center()).unwrap();
    let (x, y) = (f32::from(start.x), f32::from(start.y));
    fixture.touch(TouchPhase::Started, x, y, cx);
    fixture.touch(TouchPhase::Moved, x, y - 30., cx);
    fixture.touch(TouchPhase::Ended, x, y - 30., cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.wait("request-open", false, cx);
    let remaining = cx.update_window(fixture.window, |_, window, _| {
        let label = window.find("request-open").label().unwrap().to_owned();
        assert!(!label.contains("1/2"), "{label}");
        if label.contains("Second") {
            second.id.clone()
        } else {
            fixture.profile.id.clone()
        }
    }).unwrap();
    fixture.tap("request-open", cx);
    fixture.wait(approval, false, cx);
    assert!(matches!(fixture.last(cx), Some(Place::Project { machine, .. }) if machine == remaining));
    assert!(!fixture.shows(&"request-open".into(), cx));
}

#[gpui_kit::test]
fn a_session_approval_from_a_notification_preserves_the_drawer(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some()));
    fixture.wait("request-session", false, cx);
    fixture.pan(8., 100., 0., TouchPhase::Ended, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.wait("threads-list", false, cx);
    cx.update_window(fixture.window, |_, window, _| {
        assert!(window.find("request-session").bounds().bottom() > window.find("threads-list").bounds().top());
    }).unwrap();
    fixture.tap("request-session", cx);
    fixture.wait("request-open", true, cx);
    let model = fixture.runtime.block_on(watcher.until(ended));
    assert_eq!(model.requests.last().unwrap().decision, Some(loft_protocol::DecisionKind::AllowSession));
    assert!(fixture.drawer_open(cx));
}
