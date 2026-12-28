//! The banners of what agents ask, over any screen.

use super::machines::{ADDED, connect_behind, connect_through};
use super::*;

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
    assert!(saved.dismissed(question.as_str()));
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
    assert!(open_request(model).is_none());
    fixture.tap("add-machine", cx);
    fixture.runtime.block_on(watcher.send("Ask an async question"));
    let model = fixture.runtime.block_on(watcher.until(|m| ended(m) && open_request(m).is_some()));
    let question = open_request(model).unwrap();
    assert_eq!(model.thread.status, loft_protocol::ThreadStatus::WaitingApproval);
    fixture.wait("request-open", false, cx);
    assert!(fixture.shows(&"add".into(), cx));
    assert!(!fixture.shows(&"request-allow".into(), cx));
    assert!(!fixture.shows(&"request-session".into(), cx));
    cx.update_window(fixture.window, |_, window, _| {
        assert!(window.find("request-open").label().unwrap().contains("Which branch?"));
    }).unwrap();
    fixture.runtime.block_on(watcher.send("Answer the async question"));
    fixture.runtime.block_on(watcher.until(|m| ended(m) && open_request(m).is_none()));
    fixture.wait("request-open", true, cx);
    fixture.runtime.block_on(watcher.send("Ask an async question"));
    let again = open_request(fixture.runtime.block_on(watcher.until(|m| open_request(m).is_some()))).unwrap();
    assert_ne!(question, again);
    fixture.wait("request-open", false, cx);
    fixture.tap("request-open", cx);
    fixture.wait(SharedString::from(format!("{again}-skip")), false, cx);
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
    assert!(saved.dismissed(request.as_str()));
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
    assert!(saved.dismissed(request.as_str()));
    fixture.runtime.block_on(watcher.decide(loft_protocol::DecisionKind::Deny));
    assert_eq!(fixture.machine.calls("OpenChat"), 1);
}

/// The request of a machine added on the phone and on another machine is told once, by the
/// shortest way there, and dismissed or seen for both.
#[gpui_kit::test]
fn a_machine_reached_in_two_ways_tells_its_request_once(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let through = format!("{}/{ADDED}", fixture.profile.id);
    fixture.wait("request-open", false, cx);
    fixture.machine.add_machine(ADDED, &fixture.machine);
    connect_through(&fixture, &through, cx);
    let both_heard = |cx: &mut TestAppContext| {
        fixture.phone.read_with(cx, |phone, cx| [&fixture.profile.id, &through].into_iter().all(|id| {
            phone.agents.read(cx).store(id).is_some_and(|store| store.read(cx).pending_requests().next().is_some())
        }))
    };
    let deadline = Instant::now() + PATIENCE;
    while !both_heard(cx) {
        assert!(Instant::now() < deadline, "the request wasn't heard by both ways");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
    let told_by = |cx: &mut TestAppContext| fixture.phone.read_with(cx, |phone, cx| phone.requests.read(cx).open().map(|waiting| waiting.place.machine().to_owned()).collect::<Vec<_>>());
    assert_eq!(told_by(cx), [fixture.profile.id.as_str()]);

    fixture.ask(Ask::Project { machine: through.clone(), project: fixture.the_project_named(PROJECT) }, cx);
    fixture.wait("chat-back", false, cx);
    fixture.tap(fixture.conversation(), cx);
    fixture.wait("model-picker", false, cx);
    fixture.wait("request-open", true, cx);
    assert!(fixture.back(cx));
    fixture.tap("request-dismiss", cx);
    fixture.wait("request-open", true, cx);
}

#[gpui_kit::test]
fn notification_queue_holds_the_requests_of_two_machines(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let approval_on = |machine: &ScriptedMachine| {
        let mut watcher = fixture.runtime.block_on(Watcher::of(machine.host()));
        let model = fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some()));
        SharedString::from(format!("{}-AllowOnce", open_request(model).unwrap()))
    };
    let first_approval = approval_on(&fixture.machine);
    fixture.wait("request-open", false, cx);
    let (behind, second) = connect_behind(&fixture, cx);
    let second_approval = approval_on(&behind);
    let deadline = Instant::now() + PATIENCE;
    while fixture.phone.read_with(cx, |phone, cx| phone.requests.read(cx).open().count()) != 2 {
        assert!(Instant::now() < deadline, "missing second notification");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.tap(fixture.conversation(), cx);
    fixture.wait(first_approval.clone(), false, cx);
    cx.update_window(fixture.window, |_, window, _| {
        let banner = window.find("request-open");
        let label = banner.label().unwrap();
        assert!(label.contains(ADDED) && !label.contains("1/2"), "{label}");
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
    let (remaining, approval) = cx.update_window(fixture.window, |_, window, _| {
        let label = window.find("request-open").label().unwrap().to_owned();
        assert!(!label.contains("1/2"), "{label}");
        if label.contains(ADDED) {
            (second.clone(), second_approval.clone())
        } else {
            (fixture.profile.id.clone(), first_approval.clone())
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
