//! The inbox: what waits for the user on every machine, behind the bell, and the links that
//! open a thread.

use code_code_core::phone_notifications::{INBOX_LINK, thread_link};
use gpui_kit::{px, size};

use super::machines::ADDED;
use super::ntfy::CanOpen;
use super::*;

/// The card of what waits first, and the start of the ids of its buttons.
fn first_card(fixture: &Fixture, cx: &mut TestAppContext) -> String {
    let key = fixture.phone.read_with(cx, |phone, cx| phone.requests.read(cx).open().next().map(|waiting| waiting.key.clone()));
    format!("inbox-{}", key.expect("nothing waits"))
}

/// What the bell is called now.
fn bell(fixture: &Fixture, cx: &mut TestAppContext) -> String {
    fixture.wait("inbox-button", false, cx);
    cx.update_window(fixture.window, |_, window, _| window.find("inbox-button").label().unwrap().to_owned()).unwrap()
}

fn open_link(fixture: &Fixture, link: &str, cx: &mut TestAppContext) {
    cx.update_window(fixture.window, |_, window, cx| fixture.phone.update(cx, |phone, cx| phone.open_link(link, window, cx))).unwrap();
}

#[gpui_kit::test]
fn a_request_whose_banner_was_closed_waits_in_the_inbox_until_it_is_approved_there(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    assert_eq!(bell(&fixture, cx), "1 waiting for you");
    fixture.tap("inbox-button", cx);
    let card = first_card(&fixture, cx);
    fixture.wait(SharedString::from(card.clone()), false, cx);
    cx.update_window(fixture.window, |_, window, _| {
        let label = window.find(SharedString::from(card.clone())).label().unwrap().to_owned();
        assert!(label.starts_with("Permission") && label.contains("Scripted") && label.contains("git commit"), "{label}");
    }).unwrap();
    let height = |width: f32, cx: &mut TestAppContext| {
        VisualTestContext::from_window(fixture.window, cx).simulate_resize(size(px(width), px(640.)));
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            let (shown, allow) = (window.find(SharedString::from(card.clone())).bounds(), window.find(SharedString::from(format!("{card}-allow"))).bounds());
            assert!(allow.top() >= shown.bottom() && shown.right() <= px(width));
            shown.size.height
        }).unwrap()
    };
    assert!(height(280., cx) >= height(390., cx) + px(19.), "the command goes on under its first line");
    fixture.tap(SharedString::from(format!("{card}-allow")), cx);
    fixture.wait(SharedString::from(card), true, cx);
    let model = fixture.runtime.block_on(watcher.until(ended));
    assert_eq!(model.requests.last().unwrap().decision, Some(loft_protocol::DecisionKind::AllowOnce));
    assert!(fixture.back(cx));
    assert_eq!(bell(&fixture, cx), "Nothing waits for you");
}

#[gpui_kit::test]
fn a_question_of_the_inbox_opens_its_chat_which_back_leaves_unanswered_and_goes_once_answered_elsewhere(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.runtime.block_on(watcher.decide(loft_protocol::DecisionKind::Deny));
    fixture.tap("inbox-button", cx);
    fixture.wait("back", false, cx);
    fixture.runtime.block_on(watcher.send("Ask a test question"));
    let question = open_request(fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some()))).unwrap();
    let card = SharedString::from(format!("inbox-{}/{question}", watcher.thread_id()));
    fixture.wait(card.clone(), false, cx);
    assert!(!fixture.shows(&"request-open".into(), cx), "the inbox has it already");
    assert!(!fixture.shows(&SharedString::from(format!("{card}-allow")).into(), cx));
    fixture.tap(card, cx);
    fixture.wait(SharedString::from(format!("{question}-skip")), false, cx);
    assert!(fixture.back(cx) && fixture.back(cx));
    assert_eq!(bell(&fixture, cx), "1 waiting for you");
    fixture.runtime.block_on(watcher.decide(loft_protocol::DecisionKind::Deny));
    let deadline = Instant::now() + PATIENCE;
    while bell(&fixture, cx) != "Nothing waits for you" {
        assert!(Instant::now() < deadline, "the question answered elsewhere still waits");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui_kit::test]
fn the_inbox_names_the_machines_it_does_not_hear(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let unheard = |cx: &mut TestAppContext| fixture.phone.read_with(cx, |phone, cx| phone.agents.read(cx).unheard(cx));
    assert!(unheard(cx).is_empty());
    fixture.machine.add_machine(ADDED, &fixture.machine);
    let deadline = Instant::now() + PATIENCE;
    while unheard(cx) != [ADDED] {
        assert!(Instant::now() < deadline, "the machine added there is not named: {:?}", unheard(cx));
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The app starts for the link, before it reached the machine.
#[gpui_kit::test]
fn a_link_opens_its_thread_once_the_machine_is_reached(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    open_link(&fixture, &thread_link(watcher.thread_id().as_str()), cx);
    fixture.wait("model-picker", false, cx);
    assert!(matches!(fixture.last(cx), Some(Place::Project { project, .. }) if project.name == PROJECT));
    assert!(fixture.back(cx) && fixture.back(cx));
    fixture.wait("inbox-button", false, cx);
}

#[gpui_kit::test]
fn a_link_to_no_thread_leaves_the_user_in_the_inbox_and_one_they_left_opens_nothing(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    open_link(&fixture, "https://example.com", cx);
    assert!(!fixture.shows(&"back".into(), cx));
    open_link(&fixture, INBOX_LINK, cx);
    fixture.wait("back", false, cx);
    assert!(fixture.phone.read_with(cx, |phone, _| phone.shows_inbox() && phone.linked.is_none()));
    assert!(fixture.back(cx));
    open_link(&fixture, &thread_link("gone"), cx);
    fixture.wait("back", false, cx);
    assert!(fixture.phone.read_with(cx, |phone, _| phone.shows_inbox() && phone.linked.is_some()));
    assert!(fixture.back(cx));
    assert!(fixture.phone.read_with(cx, |phone, _| phone.linked.is_none()));
}

#[gpui_kit::test]
fn the_inbox_offers_the_ntfy_app_and_once_it_is_installed_turns_a_machine_s_notifications_on(cx: &mut TestAppContext) {
    let installed = Rc::new(std::cell::Cell::new(false));
    let app = installed.clone();
    cx.update(|cx| cx.set_global(CanOpen(Rc::new(move |link| link.starts_with("ntfy://") && app.get()))));
    let fixture = Fixture::for_navigation(cx);
    fixture.tap("inbox-button", cx);
    fixture.tap("ntfy-install", cx);
    assert_eq!(cx.opened_url().as_deref(), Some("https://play.google.com/store/apps/details?id=io.heckel.ntfy"));
    let machine = fixture.of_machine("ntfy-{id}");
    assert!(!fixture.shows(&machine.clone().into(), cx));
    installed.set(true);
    VisualTestContext::from_window(fixture.window, cx).deactivate_window();
    cx.update_window(fixture.window, |_, window, _| window.activate_window()).unwrap();
    fixture.tap(machine.clone(), cx);
    let deadline = Instant::now() + PATIENCE;
    while cx.opened_url().as_deref() != Some("ntfy://ntfy.sh/scripted?display=code-code+on+Scripted") {
        assert!(Instant::now() < deadline, "the ntfy app was not told: {:?}", cx.opened_url());
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
    fixture.wait(machine.clone(), false, cx);
    cx.update_window(fixture.window, |_, window, _| assert_eq!(window.find(machine).label(), Some("Open in ntfy: Scripted"))).unwrap();
    assert!(!fixture.shows(&"ntfy-install".into(), cx));
}

#[gpui_kit::test]
fn the_ntfy_app_is_not_offered_where_the_platform_does_not_say_whether_it_is_there(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    fixture.tap("inbox-button", cx);
    fixture.wait("back", false, cx);
    assert!(!fixture.shows(&"ntfy-install".into(), cx));
}

/// The app comes back for the link after Android ended its connections.
#[gpui_kit::test]
fn a_link_opens_its_thread_once_a_lost_machine_is_reached_again(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.machine.hang_up();
    fixture.wait_connection("unreachable", |connection| matches!(connection, Connection::Unreachable { .. }), cx);
    open_link(&fixture, &thread_link(watcher.thread_id().as_str()), cx);
    assert!(fixture.phone.read_with(cx, |phone, _| phone.shows_inbox()));
    cx.executor().advance_clock(Duration::from_secs(2));
    fixture.wait("model-picker", false, cx);
    let shown = fixture.phone.read_with(cx, |phone, cx| phone.shown_project().and_then(|(_, project)| project.read(cx).shown_thread(cx)));
    assert_eq!(shown.as_ref(), Some(watcher.thread_id()));
}
