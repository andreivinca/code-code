//! The machines: added, reached, signed in to, trusted and forgotten.

use super::*;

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
    let setup = Setup { profiles, chats, outbox: home.path().join("phone").join("outbox"), dial: Arc::new(machine), runtime: runtime.handle().clone() };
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

#[gpui_kit::test]
fn projects_keeps_the_machine_actions_separate_from_expanding_the_list(cx: &mut TestAppContext) {
    use gpui_kit::{SharedString, point, px, size};

    let fixture = Fixture::for_navigation(cx);
    let band = fixture.of_machine("machine-{id}");
    let project = fixture.of_machine("{id}-project-0");
    let lead = fixture.of_machine("lead-of-{id}");
    let open = fixture.of_machine("open-on-{id}");
    let load = fixture.of_machine("load-of-{id}");
    fixture.wait(project.clone(), false, cx);
    fixture.wait(load.clone(), false, cx);
    for width in [320., 360.] {
        cx.simulate_window_resize(fixture.window, size(px(width), px(780.)));
        cx.run_until_parked();
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            let machine = window.find(band.clone()).bounds();
            let row = window.find(project.clone()).bounds();
            let lead = window.find(lead.clone()).bounds();
            let open = window.find(open.clone()).bounds();
            let load = window.find(load.clone()).bounds();
            let add = window.find("add-machine").bounds();
            assert_eq!(machine.size, size(px(width - 32.), px(60.)));
            assert_eq!(row.size.height, px(56.));
            assert!(row.left() > machine.left() && row.top() > machine.bottom());
            assert!(add.bottom() <= machine.top());
            assert_eq!(load.center(), point(machine.left() + px(26.), machine.center().y), "the bars aren't where the icon was");
            assert!(lead.right() <= open.left() && open.right() <= machine.right());
            for action in [load, lead, open, add] {
                assert!(action.size.width >= px(44.) && action.size.height >= px(44.), "{action:?}");
            }
        }).unwrap();
    }
    assert_eq!(fixture.machine.calls("WatchLoad"), 1);
    fixture.tap(load, cx);
    fixture.wait("sheet-title", false, cx);
    cx.executor().advance_clock(Duration::from_millis(200));
    assert_eq!(fixture.machine.calls("WatchLoad"), 1, "opening the details measured the machine again");
    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("sheet-badge").is_none() && window.try_find("sheet-subtitle").is_none());
        let labels = ["CPU", "RAM", "Disk"].map(|part| window.find(SharedString::from(format!("load-part-{part}"))).label().map(str::to_owned));
        assert_eq!(labels, ["CPU 34%", "RAM 37%", "Disk 94%"].map(|label| Some(label.to_owned())));
        let (sheet, title) = (window.find("sheet-content").bounds(), window.find("sheet-title").bounds());
        let (refresh, first) = (window.find("refresh-load").bounds(), window.find("load-part-CPU").bounds());
        assert_eq!(refresh.center().y, title.center().y);
        assert_eq!(refresh.right(), first.right(), "the button doesn't end where the parts do");
        assert!(title.right() <= refresh.left() && refresh.bottom() <= first.top());
        assert!(window.find("load-part-Disk").bounds().bottom() <= sheet.bottom());
    }).unwrap();
    fixture.tap("refresh-load", cx);
    fixture.wait_until("asking the machine again how busy it is", || fixture.machine.calls("WatchLoad") == 2, cx);
    assert!(fixture.shows(&"refresh-load".into(), cx), "measuring again closed the details");
    fixture.back(cx);
    fixture.wait("sheet-content", true, cx);
    assert!(fixture.shows(&project.clone().into(), cx), "asking how busy the machine is collapsed it");
    fixture.tap(band.clone(), cx);
    assert!(!fixture.shows(&project.clone().into(), cx));
    fixture.tap(lead, cx);
    fixture.tap("chat-back", cx);
    fixture.wait(project.clone(), false, cx);
    fixture.tap("back", cx);
    fixture.wait(band.clone(), false, cx);
    assert!(!fixture.shows(&project.clone().into(), cx), "the list lost what was collapsed in it");
    fixture.tap(open, cx);
    fixture.wait("entry-2", false, cx);
    fixture.tap("back", cx);
    fixture.wait(band.clone(), false, cx);
    assert!(!fixture.shows(&project.clone().into(), cx));
    fixture.tap(band, cx);
    fixture.wait(project, false, cx);
}

#[gpui_kit::test]
fn projects_has_the_dots_of_the_active_threads_beside_adding_a_machine(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};

    let fixture = Fixture::for_navigation(cx);
    fixture.wait("active-threads", false, cx);
    for width in [320., 360.] {
        cx.simulate_window_resize(fixture.window, size(px(width), px(780.)));
        cx.run_until_parked();
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            let threads = window.find("active-threads");
            assert_eq!(threads.label(), Some("Switch threads (1 active)"));
            let (threads, add) = (threads.bounds(), window.find("add-machine").bounds());
            assert_eq!(threads.center().y, add.center().y);
            assert_eq!(threads.size.height, code_code_touch_kit::TOUCH_TARGET);
            assert!(add.left() - threads.right() >= px(8.), "the two buttons touch");
        }).unwrap();
    }
    fixture.tap("active-threads", cx);
    fixture.wait("thread-drawer-panel", false, cx);
    assert!(fixture.drawer_open(cx));
    assert!(fixture.back(cx));
    assert!(!fixture.drawer_open(cx));
    assert_eq!(fixture.screens(cx), 1);
}

/// The button loads while a machine is reached again, but not for one that stays off.
#[gpui_kit::test]
fn the_dots_of_projects_load_until_the_machine_is_back_or_stays_away(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let threads = |cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        window.try_find("active-threads").and_then(|button| button.label().map(str::to_owned))
    }).unwrap();
    let loading = Some("Switch threads (0 active, loading)");
    let known = Some("Switch threads (1 active)");
    until("knowing the threads", cx, |cx| threads(cx).as_deref() == known);
    fixture.machine.set_off(true);
    until("loading once the machine is lost", cx, |cx| threads(cx).as_deref() == loading);
    cx.executor().advance_clock(Duration::from_secs(2));
    until("giving up on the machine", cx, |cx| threads(cx).is_none());
    fixture.machine.set_off(false);
    until("knowing the threads again", cx, |cx| {
        cx.executor().advance_clock(Duration::from_secs(1));
        threads(cx).as_deref() == known
    });
}

#[gpui_kit::test]
fn the_first_connection_trusts_the_machine_and_the_home_shows_its_projects(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, None, None, |_| None);
    fixture.wait(fixture.of_machine("{id}-project-0"), false, cx);
    let trusted = fixture.phone.read_with(cx, |phone, cx| phone.fleet().read(cx).profiles().machine(&fixture.profile.id).unwrap().fingerprint.clone());
    assert_eq!(trusted.as_deref(), Some(FINGERPRINT));
    fixture.dismiss_banner(cx);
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
    let chat = ChatKey::project(&fixture.profile.id, &projects[ix]);
    let shown = fixture.phone.read_with(cx, |phone, cx| phone.fleet().read(cx).chats().borrow().shown(&chat));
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

/// Long press the project of the machine and choose to remove it: what is asked then shows.
fn choose_to_remove_the_project(fixture: &Fixture, cx: &mut TestAppContext) {
    fixture.long_press(fixture.of_machine("{id}-project-0"), cx);
    fixture.wait("sheet-title", false, cx);
    cx.update_window(fixture.window, |_, window, _| {
        assert_eq!(window.find("sheet-title").label(), Some(PROJECT));
        assert!(window.try_find("sheet-badge").is_none() && window.try_find("sheet-subtitle").is_none());
    })
    .unwrap();
    fixture.tap_label("Remove from code-code", cx);
    fixture.wait("cancel", false, cx);
}

#[gpui_kit::test]
fn a_long_press_on_a_project_removes_it_once_confirmed(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let folder = fixture.the_project_named(PROJECT).dir;
    choose_to_remove_the_project(&fixture, cx);
    fixture.tap("cancel", cx);
    assert!(!fixture.dialog_open(cx));
    assert!(fixture.machine.closed().is_empty());

    choose_to_remove_the_project(&fixture, cx);
    fixture.tap_label("Remove", cx);
    fixture.wait(fixture.of_machine("{id}-project-0"), true, cx);
    assert!(folder.exists(), "the project's files were deleted");
}

#[gpui_kit::test]
fn removing_a_project_with_unsaved_files_asks_whether_to_save_them(cx: &mut TestAppContext) {
    use code_code_core::plugin::remote::ReviewedClose;

    for (button, how) in [("save", ReviewedClose::Save), ("discard", ReviewedClose::Discard)] {
        let fixture = Fixture::for_navigation(cx);
        cx.simulate_window_resize(fixture.window, gpui_kit::size(gpui_kit::px(320.), gpui_kit::px(780.)));
        fixture.machine.leave_unsaved(&fixture.the_project_named(PROJECT).dir.join("src/session.rs"), "Original");
        choose_to_remove_the_project(&fixture, cx);
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            let [cancel, discard, save] = ["cancel", "discard", "save"].map(|id| window.find(id).bounds());
            assert!(cancel.left() >= gpui_kit::px(0.) && cancel.right() <= discard.left() && discard.right() <= save.left() && save.right() <= gpui_kit::px(320.));
        })
        .unwrap();
        fixture.tap("cancel", cx);
        assert!(!fixture.dialog_open(cx));
        assert!(fixture.machine.closed().is_empty());

        choose_to_remove_the_project(&fixture, cx);
        fixture.tap(button, cx);
        fixture.wait(fixture.of_machine("{id}-project-0"), true, cx);
        assert_eq!(fixture.machine.closed(), [how]);
    }
}

/// What the user answered about one connection's review isn't applied through another.
#[gpui_kit::test]
fn a_project_is_not_removed_once_the_connection_was_lost(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    choose_to_remove_the_project(&fixture, cx);
    fixture.machine.hang_up();
    fixture.wait_connection("unreachable", |connection| matches!(connection, Connection::Unreachable { .. }), cx);
    fixture.tap_label("Remove", cx);
    fixture.wait("home-error", false, cx);
    assert!(fixture.machine.closed().is_empty());
    assert_eq!(fixture.the_project_named(PROJECT).name, PROJECT);
}

/// The address of the machine as the phone keeps it.
fn kept_host(fixture: &Fixture, cx: &mut TestAppContext) -> (String, Option<String>) {
    fixture.phone.read_with(cx, |phone, cx| {
        let profile = phone.fleet().read(cx).profiles().machine(&fixture.profile.id).unwrap().clone();
        (profile.host, profile.fingerprint)
    })
}

#[gpui_kit::test]
fn a_long_press_on_a_machine_offers_to_edit_its_address(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    fixture.wait(fixture.of_machine("{id}-project-0"), false, cx);
    fixture.long_press(fixture.of_machine("machine-{id}"), cx);
    fixture.tap_label("Edit Scripted", cx);
    fixture.wait("save", false, cx);
    let host = cx.update_window(fixture.window, |_, window, cx| {
        for _ in 0..12 {
            window.focus_next(cx);
            window.render_frame(cx);
            if let Some(AnyInputState::Input(input)) = window.focused_input(cx)
                && input.read(cx).value() == "scripted.lan"
            {
                input.update(cx, |input, cx| input.set_value("10.0.0.2", window, cx));
                return true;
            }
        }
        false
    });
    assert!(host.unwrap(), "the form doesn't show the address");
    fixture.tap("save", cx);
    fixture.wait("save", true, cx);
    fixture.wait(fixture.of_machine("{id}-project-0"), false, cx);
    assert_eq!(kept_host(&fixture, cx), ("10.0.0.2".into(), Some(FINGERPRINT.into())));
}

/// The form stays while the machine it edits comes online behind it.
#[gpui_kit::test]
fn a_machine_reached_meanwhile_does_not_close_the_form_that_edits_it(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), Some("secret"), |_| None);
    fixture.tap(fixture.of_machine("machine-{id}"), cx);
    fixture.wait("sign-in", false, cx);
    fixture.tap("edit", cx);
    fixture.wait("save", false, cx);
    fixture.phone.update(cx, |phone, cx| {
        let machine = phone.fleet().read(cx).connected(&fixture.profile.id).unwrap().clone();
        machine.update(cx, |machine, cx| machine.sign_in("secret".into(), cx));
    });
    fixture.wait_connection("online", Connection::is_online, cx);
    assert!(fixture.shows(&"save".into(), cx), "the form left while the user filled it in");
    assert!(fixture.back(cx));
    fixture.wait(fixture.of_machine("{id}-project-0"), false, cx);
}

/// Tailscale SSH lets a device in once the user approved it at a link.
#[gpui_kit::test]
fn a_machine_that_waits_to_be_approved_shows_its_link(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), Some("secret"), |_| None);
    let approved = fixture.machine.ask_approval("# To authenticate, visit: https://login.example.com/a/1");
    fixture.tap(fixture.of_machine("machine-{id}"), cx);
    fixture.wait("sign-in", false, cx);
    fixture.type_text("secret", cx);
    fixture.tap("sign-in", cx);
    fixture.tap("approve", cx);
    assert_eq!(cx.opened_url().as_deref(), Some("https://login.example.com/a/1"));
    approved.notify_one();
    fixture.wait(fixture.of_machine("{id}-project-0"), false, cx);
}

#[gpui_kit::test]
fn back_returns_to_the_projects_where_pressed_twice_it_closes_the_app(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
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
    fixture.dismiss_banner(cx);
    fixture.tap("chat-back", cx);
    fixture.wait(fixture.of_machine("{id}-project-0"), false, cx);
    assert!(!fixture.shows(&fixture.of_machine("machine-{id}").into(), cx), "the Lead is not above its machine's list");
    fixture.tap("back", cx);
    fixture.wait(fixture.of_machine("machine-{id}"), false, cx);
    assert_eq!(fixture.last(cx), None);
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

/// The name the scripted machine gives the one it added.
pub(super) const ADDED: &str = "buildbox";

/// A machine of its own that the fixture's machine added as [`ADDED`], and its id on the phone.
fn add_behind(fixture: &Fixture) -> (ScriptedMachine, String) {
    let behind = fixture.runtime.block_on(ScriptedMachine::start(&fixture.home.path().join("behind"), PACE)).unwrap();
    fixture.machine.add_machine(ADDED, &behind);
    (behind, format!("{}/{ADDED}", fixture.profile.id))
}

/// Wait until the host of machine `id` said which threads it has.
pub(super) fn until_threads_known(fixture: &Fixture, id: &str, cx: &mut TestAppContext) {
    until("hearing the machine's threads", cx, |cx| {
        fixture.phone.read_with(cx, |phone, cx| phone.agents.read(cx).store(id).is_some_and(|store| store.read(cx).knows_threads()))
    });
}

/// Connect the phone to a machine of its own that the fixture's machine added: it and its id.
pub(super) fn connect_behind(fixture: &Fixture, cx: &mut TestAppContext) -> (ScriptedMachine, String) {
    let (behind, id) = add_behind(fixture);
    connect_through(fixture, &id, cx);
    (behind, id)
}

/// Connect the phone to machine `id`, which the fixture's machine added.
pub(super) fn connect_through(fixture: &Fixture, id: &str, cx: &mut TestAppContext) {
    until("hearing of the machine added", cx, |cx| {
        fixture.phone.update(cx, |phone, cx| phone.fleet.update(cx, |fleet, cx| fleet.machine(id, cx))).is_some()
    });
    until_threads_known(fixture, id, cx);
}

/// Wait until `done`, which `what` names.
#[track_caller]
pub(super) fn until(what: &str, cx: &mut TestAppContext, done: impl Fn(&mut TestAppContext) -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !done(cx) {
        assert!(Instant::now() < deadline, "{what} didn't happen in time");
        std::thread::sleep(Duration::from_millis(10));
        cx.run_until_parked();
    }
}

/// How the phone's connection to machine `id` is.
fn connection_of(fixture: &Fixture, id: &str, cx: &mut TestAppContext) -> Connection {
    fixture.phone.read_with(cx, |phone, cx| phone.fleet().read(cx).connected(id).unwrap().read(cx).connection().clone())
}

/// Whether the phone has machine `id` online.
fn is_online(fixture: &Fixture, id: &str, cx: &mut TestAppContext) -> bool {
    fixture.phone.read_with(cx, |phone, cx| phone.fleet().read(cx).connected(id).is_some_and(|machine| machine.read(cx).connection().is_online()))
}

#[gpui_kit::test]
fn a_machine_another_one_added_shows_under_it_and_opens_through_it(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let (behind, id) = add_behind(&fixture);
    let band = SharedString::from(format!("machine-{id}"));
    let project = SharedString::from(format!("{id}-project-0"));
    fixture.wait(band.clone(), false, cx);
    assert_eq!(behind.watching(), 0, "the phone connected to it before the user opened it");

    fixture.tap(band.clone(), cx);
    fixture.wait(project.clone(), false, cx);
    assert_eq!(behind.watching(), 1);
    fixture.tap("request-dismiss", cx);
    fixture.tap(band.clone(), cx);
    fixture.wait(project.clone(), true, cx);
    fixture.tap(band, cx);
    let watched = behind.calls("OpenChat");
    fixture.tap(project, cx);
    fixture.wait("chat-back", false, cx);
    assert!(matches!(fixture.last(cx), Some(Place::Project { machine, .. }) if machine == id));
    until("opening its chat", cx, |_| behind.calls("OpenChat") > watched);
    let conversation = fixture.runtime.block_on(Watcher::of(behind.host())).thread_id().clone();
    fixture.tap(SharedString::from(format!("thread-{conversation}")), cx);
    fixture.tap(destination("explorer"), cx);
    fixture.wait("explorer-src", false, cx);
    assert!(behind.calls("list_files") > 0);
    assert_eq!(fixture.machine.calls("list_files"), 0, "its files were read on the machine that added it");
}

/// Below a Lead is the list of its machine alone, as the desktop's Projects panel follows
/// the Lead: Back from the Lead shows it, and another one all the machines.
#[gpui_kit::test]
fn back_from_a_lead_lists_its_machine_alone(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let (_behind, id) = add_behind(&fixture);
    let band = SharedString::from(format!("machine-{id}"));
    let project = SharedString::from(format!("{id}-project-0"));
    let above = fixture.of_machine("{id}-project-0");
    fixture.tap(band.clone(), cx);
    fixture.wait(project.clone(), false, cx);
    fixture.tap("request-dismiss", cx);
    fixture.tap(SharedString::from(format!("lead-of-{id}")), cx);
    fixture.tap("chat-back", cx);
    fixture.wait(project.clone(), false, cx);
    for other in [above.clone(), fixture.of_machine("machine-{id}"), band.clone(), "add-machine".into()] {
        assert!(!fixture.shows(&other.clone().into(), cx), "{other} shows on the machine's own list");
    }
    assert!(fixture.shows(&"active-threads".into(), cx));

    fixture.tap(SharedString::from(format!("open-on-{id}")), cx);
    fixture.wait("entry-2", false, cx);
    fixture.tap("back", cx);
    fixture.tap(project.clone(), cx);
    fixture.wait("chat-back", false, cx);
    assert!(fixture.back(cx));
    fixture.wait(project.clone(), false, cx);
    assert!(!fixture.shows(&above.clone().into(), cx), "Back from its project left the machine's list");
    assert!(fixture.back(cx));
    fixture.wait(above, false, cx);
    assert!(fixture.shows(&band.into(), cx));
    assert_eq!(fixture.screens(cx), 1);
}

/// The list of a machine alone says what keeps it from being online, as its band does,
/// and leaves for all the machines once the machine is removed.
#[gpui_kit::test]
fn the_list_of_a_machine_offline_shows_its_band(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some("SHA256:before"), None, |profile| Some(Place::Lead { machine: profile.id.clone(), home: "/home/me".into() }));
    fixture.wait_connection("refused for its key", |connection| matches!(connection, Connection::Untrusted(_)), cx);
    fixture.tap("chat-back", cx);
    let band = fixture.of_machine("machine-{id}");
    fixture.wait(band.clone(), false, cx);
    assert!(!fixture.shows(&fixture.of_machine("open-on-{id}").into(), cx));
    fixture.tap(band.clone(), cx);
    fixture.wait("trust", false, cx);
    assert!(fixture.back(cx));
    fixture.wait(band.clone(), false, cx);
    fixture.long_press(band, cx);
    fixture.tap_label("Remove Scripted", cx);
    fixture.wait("add-first-machine", false, cx);
    assert_eq!(fixture.screens(cx), 1);
}

#[gpui_kit::test]
fn a_machine_behind_two_others_opens_through_both(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let (behind, id) = add_behind(&fixture);
    let farthest = fixture.runtime.block_on(ScriptedMachine::start(&fixture.home.path().join("farthest"), PACE)).unwrap();
    behind.add_machine("rack", &farthest);
    fixture.tap(SharedString::from(format!("machine-{id}")), cx);
    fixture.tap("request-dismiss", cx);
    fixture.tap(SharedString::from(format!("machine-{id}/rack")), cx);
    fixture.wait(SharedString::from(format!("{id}/rack-project-0")), false, cx);
    assert_eq!(farthest.watching(), 1);
}

/// `ssh` asks for a machine's password on the one that added it: the phone asks for it
/// by itself once the user connects, as for a machine added on the phone.
#[gpui_kit::test]
fn a_machine_another_one_added_asks_for_its_password(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let (behind, id) = add_behind(&fixture);
    behind.ask_password("secret");
    fixture.tap(SharedString::from(format!("machine-{id}")), cx);
    fixture.wait("sign-in", false, cx);
    assert!(fixture.shows(&"edit".into(), cx) && fixture.shows(&"forget".into(), cx));
    assert_eq!(fixture.keyboard(cx).input_action, TextInputAction::Go);
    fixture.type_text("wrong", cx);
    fixture.tap("sign-in", cx);
    until("asking again", cx, |cx| matches!(connection_of(&fixture, &id, cx), Connection::Asking { refused: true, .. }));
    fixture.type_text("secret", cx);
    fixture.tap("sign-in", cx);
    fixture.wait(SharedString::from(format!("{id}-project-0")), false, cx);
    assert!(!fixture.shows(&"back".into(), cx), "the machine's screen stayed once it was online");
}

/// A question that waited longer than the machine does for its answer is asked again
/// once the user turns to it.
#[gpui_kit::test]
fn a_question_left_too_long_is_asked_again(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let (behind, id) = add_behind(&fixture);
    behind.ask_password("secret");
    let band = SharedString::from(format!("machine-{id}"));
    fixture.tap(band.clone(), cx);
    fixture.wait("sign-in", false, cx);
    assert!(fixture.back(cx));
    let asked_at = |cx: &mut TestAppContext| match connection_of(&fixture, &id, cx) {
        Connection::Asking { since, .. } => Some(since),
        _ => None,
    };
    let first = asked_at(cx).unwrap();
    fixture.tap(band.clone(), cx);
    assert_eq!(asked_at(cx), Some(first), "a question still fresh was asked again");
    assert!(fixture.back(cx));
    cx.executor().advance_clock(Duration::from_secs(200));
    fixture.tap(band, cx);
    until("asking again", cx, |cx| asked_at(cx).is_some_and(|since| since > first));
    fixture.type_text("secret", cx);
    fixture.tap("sign-in", cx);
    fixture.wait(SharedString::from(format!("{id}-project-0")), false, cx);
}

/// The app starts where the user was, before the machine in between is online.
#[gpui_kit::test]
fn the_phone_starts_again_on_a_machine_another_one_added(cx: &mut TestAppContext) {
    let place = |profile: &Profile| Place::Lead { machine: format!("{}/{ADDED}", profile.id), home: "/home/me".into() };
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), Some("secret"), |profile| Some(place(profile)));
    let (behind, id) = add_behind(&fixture);
    fixture.wait_connection("asking for the password", |connection| matches!(connection, Connection::PasswordNeeded { .. }), cx);
    fixture.phone.update(cx, |phone, cx| {
        let machine = phone.fleet().read(cx).connected(&fixture.profile.id).unwrap().clone();
        machine.update(cx, |machine, cx| machine.sign_in("secret".into(), cx));
    });
    until("reaching the machine", cx, |cx| is_online(&fixture, &id, cx));
    until("opening its Lead's chat", cx, |_| behind.calls("OpenChat") > 0);
    assert_eq!(fixture.last(cx), Some(place(&fixture.profile)));
}

#[gpui_kit::test]
fn a_machine_another_one_added_comes_back_with_it(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let (_behind, id) = add_behind(&fixture);
    fixture.tap(SharedString::from(format!("machine-{id}")), cx);
    until("reaching the machine", cx, |cx| is_online(&fixture, &id, cx));
    fixture.machine.hang_up();
    until("losing both machines", cx, |cx| !is_online(&fixture, &id, cx) && !fixture.connection(cx).is_online());
    until("reaching the machine again", cx, |cx| {
        cx.executor().advance_clock(Duration::from_secs(1));
        is_online(&fixture, &id, cx)
    });
    fixture.wait(SharedString::from(format!("{id}-project-0")), false, cx);
}

#[gpui_kit::test]
fn a_machine_removed_where_it_was_added_goes_from_the_phone(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let (behind, id) = add_behind(&fixture);
    let band = SharedString::from(format!("machine-{id}"));
    fixture.tap(band.clone(), cx);
    until("reaching the machine", cx, |cx| is_online(&fixture, &id, cx));
    fixture.machine.remove_machine(ADDED);
    fixture.wait(band, true, cx);
    until("leaving the machine", cx, |_| behind.watching() == 0);
    assert!(fixture.connection(cx).is_online());
}

/// Long press the band of machine `id` and choose `action`.
fn choose_on_band(fixture: &Fixture, id: &str, action: &'static str, cx: &mut TestAppContext) {
    fixture.long_press(SharedString::from(format!("machine-{id}")), cx);
    fixture.wait("sheet-content", false, cx);
    fixture.tap_label(action, cx);
}

#[gpui_kit::test]
fn a_machine_another_one_added_is_edited_and_removed_from_its_band(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let (behind, id) = add_behind(&fixture);
    fixture.tap(SharedString::from(format!("machine-{id}")), cx);
    until("reaching the machine", cx, |cx| is_online(&fixture, &id, cx));

    choose_on_band(&fixture, &id, "Edit buildbox", cx);
    fixture.wait("save", false, cx);
    fixture.type_text("2", cx);
    fixture.tap("save", cx);
    fixture.wait("save", true, cx);
    let moved = format!("{id}2");
    until("reaching the machine at its new address", cx, |cx| is_online(&fixture, &moved, cx));
    assert!(fixture.phone.read_with(cx, |phone, cx| phone.fleet().read(cx).connected(&id).is_none()));

    choose_on_band(&fixture, &moved, "Remove buildbox2", cx);
    fixture.wait(SharedString::from(format!("machine-{moved}")), true, cx);
    until("leaving the machine", cx, |_| behind.watching() == 0);
    assert!(fixture.connection(cx).is_online());
}

/// Nothing but the user connects to a machine they disconnected from, nor to those behind it.
#[gpui_kit::test]
fn a_machine_disconnected_from_waits_for_the_user_to_connect(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let (behind, id) = add_behind(&fixture);
    fixture.tap(SharedString::from(format!("machine-{id}")), cx);
    until("reaching the machine", cx, |cx| is_online(&fixture, &id, cx));

    choose_on_band(&fixture, &id, "Disconnect buildbox", cx);
    until("leaving the machine behind", cx, |_| behind.watching() == 0);
    assert!(fixture.connection(cx).is_online());
    fixture.tap(SharedString::from(format!("machine-{id}")), cx);
    until("reaching the machine again", cx, |cx| is_online(&fixture, &id, cx));

    choose_on_band(&fixture, &fixture.profile.id, "Disconnect Scripted", cx);
    until("leaving both machines", cx, |_| behind.watching() == 0 && fixture.machine.watching() == 0);
    fixture.phone.update(cx, |phone, cx| phone.fleet.update(cx, |fleet, cx| fleet.resume(cx)));
    cx.executor().advance_clock(Duration::from_secs(60));
    cx.run_until_parked();
    assert!(matches!(fixture.connection(cx), Connection::Disconnected) && fixture.machine.watching() == 0);
    fixture.tap(fixture.of_machine("machine-{id}"), cx);
    fixture.wait(fixture.of_machine("{id}-project-0"), false, cx);
}

#[gpui_kit::test]
fn forgetting_a_machine_leaves_those_reached_through_it(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let (behind, id) = add_behind(&fixture);
    fixture.tap(SharedString::from(format!("machine-{id}")), cx);
    until("reaching the machine", cx, |cx| is_online(&fixture, &id, cx));
    fixture.phone.update(cx, |phone, cx| phone.fleet.update(cx, |fleet, cx| fleet.forget(&fixture.profile.id, cx).unwrap()));
    until("leaving the machine", cx, |_| behind.watching() == 0);
    assert!(fixture.phone.read_with(cx, |phone, cx| phone.fleet().read(cx).connected(&id).is_none()));
}
