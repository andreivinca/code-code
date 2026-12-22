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
