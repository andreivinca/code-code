//! The drawer of the threads of every project and machine.

use std::collections::HashSet;

use agent_chat_ui::active::LeadOf;
use code_code_chat::closing::CLOSE_CHAT_THREAD;

use super::machines::{ADDED, connect_behind, connect_through, until, until_threads_known};
use super::*;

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
    let part = |name: &'static str| ElementId::NamedChild(ElementId::from(name).into(), key.clone());
    let (row, close_id) = (part("active-threads"), part("drawer-close-thread"));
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
            let title = window.find(part("drawer-title")).bounds();
            let branch = window.find(part("drawer-branch")).bounds();
            let changes = window.find(part("drawer-changes")).bounds();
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
    // Both profiles reach the same machine, whose thread counts once.
    let mut second = fixture.profile.clone();
    second.id = new_id();
    second.name = "Second".into();
    fixture.phone.update(cx, |phone, cx| phone.fleet.update(cx, |fleet, cx| fleet.put(second.clone(), cx).unwrap()));
    until_threads_known(&fixture, &second.id, cx);
    count(1, cx);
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
    let (_behind, _) = connect_behind(&fixture, cx);
    count(2, cx);
    fixture.machine.remove_machine(ADDED);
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
            thread_id, activity: loft_protocol::ThreadActivity::Open, stop: false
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
    let dots_in = |color: fn(&agent_chat_ui::theme::Palette) -> gpui_kit::Hsla, id: ElementId, cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            let lead = color(&agent_chat_ui::theme::Palette::of(cx));
            let part = window.find(id).bounds().scale(window.scale_factor());
            let bordered = |q: &&gpui_kit::Quad| part.contains(&q.bounds.center()) && q.border_color == lead && q.border_widths.left.0 > 0.;
            // Each side of a border is a quad of its own, over the same bounds.
            let mut dots: Vec<_> = window.painted_quads().iter().filter(bordered).map(|q| q.bounds).collect();
            dots.dedup();
            dots.len()
        }).unwrap()
    };
    let golden_dots = |id: ElementId, cx: &mut TestAppContext| dots_in(|p| p.lead, id, cx);
    assert_eq!(golden_dots("active-threads".into(), cx), 1, "only the Lead's thread is golden among the button's dots");
    assert_eq!(golden_dots(row(&drafts[1]), cx), 1);
    assert_eq!(golden_dots(row(&drafts[0]), cx), 0);
    let make_test_machine = |on: bool, cx: &mut TestAppContext| {
        let fleet = cx.update(|cx| fixture.phone.read(cx).fleet.clone());
        cx.update(|cx| fleet.read(cx).set_test_machine(&fixture.profile.id, on, cx)).detach();
        let expected = LeadOf::of(on);
        until("the machine says what it is", cx, |cx| cx.update(|cx| fleet.read(cx).lead_of(&fixture.profile.id, cx)) == expected);
    };
    make_test_machine(true, cx);
    assert_eq!((golden_dots(row(&drafts[1]), cx), dots_in(|p| p.test_lead, row(&drafts[1]), cx)), (0, 1), "a test machine's Lead is green");
    make_test_machine(false, cx);
    assert_eq!(golden_dots(row(&drafts[1]), cx), 1);
    fixture.tap("threads-project", cx);
    fixture.tap("threads-list", cx);
    cx.update_window(fixture.window, |_, window, _| {
        assert!(window.find(row(&drafts[1])).bounds().top() < window.find(row(&drafts[0])).bounds().top());
    }).unwrap();

    let title = |cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("chat-title").and_then(|title| title.label().map(str::to_owned))
        }).unwrap()
    };
    assert_eq!(title(cx).as_deref(), Some(PROJECT));
    fixture.tap(row(&drafts[1]), cx);
    fixture.settle(cx);
    assert_eq!(title(cx).as_deref(), Some("Scripted"), "a Lead's thread is under the name of its machine");
}

#[gpui_kit::test]
fn the_drawer_opens_a_working_thread_on_another_machine_even_if_collapsed(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let (behind, second) = connect_behind(&fixture, cx);
    let first = fixture.runtime.block_on(Watcher::of(fixture.machine.host())).thread_id().clone();
    let mut watcher = fixture.runtime.block_on(Watcher::of(behind.host()));
    let model = fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some()));
    let approval = SharedString::from(format!("{}-AllowOnce", open_request(model).unwrap()));
    let thread = watcher.thread_id().clone();
    let row = |machine: &str| {
        let thread = match machine == second {
            true => &thread,
            false => &first,
        };
        active_row(machine, thread)
    };
    // Only the thread in the viewer should have a selected background
    // across the whole row.
    let check_selection = |shown: Option<&str>, cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            let selected = agent_chat_ui::theme::Palette::of(cx).selected;
            for machine in [&fixture.profile.id, &second] {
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
    fixture.wait(SharedString::from(format!("{second}-project-0")), false, cx);
    fixture.tap("request-dismiss", cx);
    fixture.tap(SharedString::from(format!("machine-{second}")), cx);
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.wait("chat-back", false, cx);
    fixture.pan(8., 130., 0., TouchPhase::Ended, cx);
    assert!(fixture.drawer_open(cx));
    fixture.wait(row(&fixture.profile.id), false, cx);
    fixture.wait(row(&second), false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.tap("threads-machine", cx);
    check_selection(None, cx);
    fixture.tap(row(&second), cx);
    assert!(!fixture.drawer_open(cx));
    fixture.wait(approval, false, cx);
    assert!(matches!(fixture.last(cx), Some(Place::Project { machine, project }) if machine == second && project.name == PROJECT));
    let reopen = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_secs(1));
        fixture.wait("thread-drawer-panel", true, cx);
        fixture.pan(8., 130., 0., TouchPhase::Ended, cx);
        fixture.wait(row(&second), false, cx);
        cx.executor().advance_clock(Duration::from_secs(1));
    };
    reopen(cx);
    check_selection(Some(&second), cx);
    fixture.tap("threads-list", cx);
    check_selection(Some(&second), cx);
    fixture.tap(row(&fixture.profile.id), cx);
    fixture.wait("model-picker", false, cx);
    reopen(cx);
    check_selection(Some(&fixture.profile.id), cx);
}

/// Back follows the thread on screen, not the chats the user came through.
#[gpui_kit::test]
fn back_from_a_thread_chosen_in_a_lead_goes_to_its_project_then_to_the_machines(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let (_behind, second) = connect_behind(&fixture, cx);
    let host = fixture.machine.host();
    let project = fixture.runtime.block_on(Watcher::of(host)).thread_id().clone();
    let home = fixture.machine.home().to_string_lossy().into_owned();
    let lead = fixture.runtime.block_on(host.draft_thread(home, None, "Plan")).unwrap();
    let (desktop, _events) = fixture.runtime.block_on(agent_chat_connect::connect(&host.place(), loft_protocol::ClientKind::LocalUi, "test")).unwrap();
    fixture.runtime.block_on(desktop.request(loft_protocol::Request::SetThreadActive { thread_id: lead.clone(), activity: loft_protocol::ThreadActivity::Open, stop: false })).unwrap();
    let machine = fixture.profile.id.clone();
    let choose = |thread: &ThreadId, cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_secs(1));
        fixture.wait("thread-drawer-panel", true, cx);
        fixture.pan(8., 130., 0., TouchPhase::Ended, cx);
        fixture.wait(active_row(&machine, thread), false, cx);
        cx.executor().advance_clock(Duration::from_secs(1));
        fixture.tap(active_row(&machine, thread), cx);
        fixture.wait("model-picker", false, cx);
    };
    let chat = |cx: &mut TestAppContext| fixture.phone.read_with(cx, |phone, _| phone.shown_project().map(|(_, screen)| screen.entity_id()));
    fixture.tap("request-dismiss", cx);
    fixture.tap(SharedString::from(format!("lead-of-{second}")), cx);
    fixture.wait("chat-back", false, cx);

    choose(&project, cx);
    let first = chat(cx);
    assert_eq!(fixture.screens(cx), 2);
    choose(&lead, cx);
    assert!(matches!(fixture.last(cx), Some(Place::Lead { .. })));
    assert_eq!(fixture.screens(cx), 3, "a Lead is above the list of its machine");
    choose(&project, cx);
    assert_eq!(chat(cx), first, "the chat came back without its drafts");

    assert!(fixture.back(cx));
    fixture.wait(SharedString::from(format!("thread-{project}")), false, cx);
    assert!(matches!(fixture.last(cx), Some(Place::Project { .. })));
    assert!(fixture.back(cx));
    assert_eq!(fixture.screens(cx), 1);
    fixture.wait("add-machine", false, cx);
    assert!(fixture.phone.read_with(cx, |phone, _| phone.left.is_empty()));

    choose(&lead, cx);
    assert!(fixture.back(cx));
    fixture.wait(SharedString::from(format!("thread-{lead}")), false, cx);
    assert!(matches!(fixture.last(cx), Some(Place::Lead { .. })));
}

/// The crown opens the thread used last, not the one that worked last, for as long as it is
/// active; then another active one, and the list once there is none.
#[gpui_kit::test]
fn a_lead_opens_on_its_active_thread_used_last_or_on_its_list(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let host = fixture.machine.host();
    let home = fixture.machine.home().to_string_lossy().into_owned();
    let machine = fixture.profile.id.clone();
    let crown = fixture.of_machine("lead-of-{id}");
    let (desktop, _events) = fixture.runtime.block_on(agent_chat_connect::connect(&host.place(), loft_protocol::ClientKind::LocalUi, "test")).unwrap();
    let set = |thread: &ThreadId, activity| {
        fixture.runtime.block_on(desktop.request(loft_protocol::Request::SetThreadActive { thread_id: thread.clone(), activity, stop: false })).unwrap();
    };
    let [used, newer] = ["Plan", "Review"].map(|title| {
        let thread = fixture.runtime.block_on(host.draft_thread(home.clone(), None, title)).unwrap();
        set(&thread, loft_protocol::ThreadActivity::Open);
        thread
    });
    let chat = ChatKey::lead(&machine, home);
    let active = |cx: &mut TestAppContext| -> HashSet<ThreadId> {
        fixture.phone.read_with(cx, |phone, cx| phone.agents.read(cx).active(&chat, cx).into_iter().map(|dot| dot.id).collect())
    };
    let shown = |cx: &mut TestAppContext| fixture.phone.read_with(cx, |phone, cx| phone.shown_project().and_then(|(_, screen)| screen.read(cx).shown_thread(cx)));
    let to_home = |cx: &mut TestAppContext| {
        while fixture.screens(cx) > 1 {
            assert!(fixture.back(cx));
        }
        fixture.wait(crown.clone(), false, cx);
    };
    until("both threads active", cx, |cx| active(cx).len() == 2);

    fixture.tap(crown.clone(), cx);
    fixture.wait("model-picker", false, cx);
    assert!(fixture.back(cx));
    fixture.tap(SharedString::from(format!("thread-{used}")), cx);
    until("the thread used", cx, |cx| shown(cx).as_ref() == Some(&used));
    to_home(cx);
    set(&newer, loft_protocol::ThreadActivity::Open);

    fixture.tap(crown.clone(), cx);
    until("the thread used last", cx, |cx| shown(cx).as_ref() == Some(&used));
    to_home(cx);

    set(&used, loft_protocol::ThreadActivity::Close);
    until("one thread active", cx, |cx| active(cx) == HashSet::from([newer.clone()]));
    fixture.tap(crown.clone(), cx);
    until("the other active thread", cx, |cx| shown(cx).as_ref() == Some(&newer));
    to_home(cx);

    set(&newer, loft_protocol::ThreadActivity::Close);
    until("no thread active", cx, |cx| active(cx).is_empty());
    fixture.tap(crown.clone(), cx);
    fixture.wait(SharedString::from(format!("thread-{used}")), false, cx);
    assert_eq!(shown(cx), None);
}

/// The Lead's chat does not turn from green to gold each time the phone connects again.
#[gpui_kit::test]
fn a_test_machine_is_known_as_one_while_it_is_away(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let (fleet, id) = (cx.update(|cx| fixture.phone.read(cx).fleet.clone()), fixture.profile.id.clone());
    cx.update(|cx| fleet.read(cx).set_test_machine(&id, true, cx)).detach();
    let is_green = |cx: &mut TestAppContext| cx.update(|cx| fleet.read(cx).lead_of(&id, cx)) == LeadOf::TestMachine;
    until("the machine says what it is", cx, is_green);
    fixture.machine.set_off(true);
    until("the machine is away", cx, |cx| cx.update(|cx| fleet.read(cx).online(cx).count()) == 0);
    assert!(is_green(cx));
}

/// The crown of a machine tells how its Lead's threads stand, not its projects'.
#[gpui_kit::test]
fn the_crown_tells_what_the_lead_s_threads_ask(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let host = fixture.machine.host();
    let labelled = |label: &str, cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find_by_label(label).is_some_and(|found| found.path().last() == Some(&fixture.of_machine("lead-of-{id}").into()))
        }).unwrap()
    };
    let mut project = fixture.runtime.block_on(Watcher::of(host));
    fixture.runtime.block_on(project.until(|model| open_request(model).is_some()));
    fixture.wait("request-dismiss", false, cx);
    fixture.tap("request-dismiss", cx);
    assert!(labelled("Lead", cx), "a project's question shows on the crown");

    let home = fixture.machine.home().to_string_lossy().into_owned();
    let lead = fixture.runtime.block_on(host.draft_thread(home, None, "Plan")).unwrap();
    let (desktop, _events) = fixture.runtime.block_on(agent_chat_connect::connect(&host.place(), loft_protocol::ClientKind::LocalUi, "test")).unwrap();
    fixture.runtime.block_on(desktop.request(loft_protocol::Request::SendMessage { thread_id: lead, text: "Plan it".into(), attachments: Vec::new() })).unwrap();
    until("the Lead's question", cx, |cx| labelled("Lead, Approve", cx));
}

/// The drawer's row of the active `thread` of `machine`.
fn active_row(machine: &str, thread: &ThreadId) -> ElementId {
    ElementId::NamedChild(ElementId::from("active-threads").into(), format!("{machine}/{thread}").into())
}

/// A machine added on the phone and on another machine lists its threads once, by the
/// shortest way there, but the one on screen by the way it was opened.
#[gpui_kit::test]
fn a_machine_reached_in_two_ways_lists_its_threads_once(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    fixture.machine.add_machine(ADDED, &fixture.machine);
    let (direct, through) = (fixture.profile.id.clone(), format!("{}/{ADDED}", fixture.profile.id));
    connect_through(&fixture, &through, cx);
    let thread = fixture.runtime.block_on(Watcher::of(fixture.machine.host())).thread_id().clone();
    let open_drawer = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_secs(1));
        fixture.wait("thread-drawer-panel", true, cx);
        fixture.pan(8., 130., 0., TouchPhase::Ended, cx);
        cx.executor().advance_clock(Duration::from_secs(1));
    };
    open_drawer(cx);
    fixture.wait(active_row(&direct, &thread), false, cx);
    assert!(!fixture.shows(&active_row(&through, &thread), cx), "the thread is listed by the longer way too");
    assert!(fixture.back(cx));
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.wait("thread-drawer-panel", true, cx);

    let project = fixture.the_project_named(PROJECT);
    fixture.ask(Ask::Project { machine: through.clone(), project }, cx);
    fixture.tap(SharedString::from(format!("thread-{thread}")), cx);
    fixture.wait("model-picker", false, cx);
    open_drawer(cx);
    fixture.wait(active_row(&through, &thread), false, cx);
    assert!(!fixture.shows(&active_row(&direct, &thread), cx), "the thread on screen is listed twice");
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
        fixture.runtime.block_on(desktop.request(loft_protocol::Request::SetThreadActive { thread_id: id.clone(), activity, stop: false })).unwrap();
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
    fixture.tap("reopen-thread", cx);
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
        thread_id: id.clone(), activity: loft_protocol::ThreadActivity::Open, stop: false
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
        fixture.wait_until("the thread closes", || fixture.threads_in(&dir).iter().any(|t| t.id == id && t.active_at_ms == Some(0)), cx);
        if !visible {
            fixture.tap(key("closed-threads"), cx);
            fixture.wait("reopen-thread", false, cx);
            cx.executor().advance_clock(Duration::from_secs(1));
            fixture.wait("thread-drawer-panel", true, cx);
            fixture.tap("reopen-thread", cx);
            fixture.wait("model-picker", false, cx);
        }
    }
}

/// Long press `row`, of the thread called `before`, and have it called `title`.
#[track_caller]
fn rename_from(fixture: &Fixture, row: ElementId, before: &str, title: &str, cx: &mut TestAppContext) {
    fixture.long_press(row, cx);
    fixture.wait("sheet-title", false, cx);
    cx.update_window(fixture.window, |_, window, _| assert_eq!(window.find("sheet-title").label(), Some(before))).unwrap();
    fixture.tap_label("Rename", cx);
    fixture.wait("thread-title", false, cx);
    fixture.type_text(title, cx);
    cx.update_window(fixture.window, |_, window, cx| window.press("enter", cx)).unwrap();
    fixture.wait("thread-title", true, cx);
}

#[gpui_kit::test]
fn a_long_press_renames_a_thread_in_the_drawer_and_in_the_chat_s_list(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let host = fixture.machine.host();
    let home = fixture.machine.home().to_string_lossy().into_owned();
    let id = fixture.runtime.block_on(host.draft_thread(home.clone(), None, "Plan")).unwrap();
    let (desktop, _events) = fixture.runtime.block_on(agent_chat_connect::connect(&host.place(), loft_protocol::ClientKind::LocalUi, "test")).unwrap();
    let set = |activity| {
        fixture.runtime.block_on(desktop.request(loft_protocol::Request::SetThreadActive { thread_id: id.clone(), activity, stop: false })).unwrap();
    };
    let key = |list: &'static str| ElementId::NamedChild(ElementId::from(list).into(), format!("{}/{}", fixture.profile.id, id).into());
    let titled = |title: &str| fixture.threads_in(&home).iter().any(|thread| thread.id == id && thread.title == title);
    set(loft_protocol::ThreadActivity::Open);
    fixture.pan(8., 100., 0., TouchPhase::Ended, cx);
    fixture.wait(key("active-threads"), false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    let opened = fixture.machine.calls("OpenChat");
    rename_from(&fixture, key("active-threads"), "Plan", "While active", cx);
    fixture.wait_until("the active thread is renamed", || titled("While active"), cx);
    set(loft_protocol::ThreadActivity::Close);
    rename_from(&fixture, key("closed-threads"), "While active", "Once closed", cx);
    fixture.wait_until("the closed thread is renamed", || titled("Once closed"), cx);
    assert!(fixture.drawer_open(cx));
    assert_eq!(fixture.machine.calls("OpenChat"), opened);

    assert!(fixture.back(cx), "the drawer lost the keys to the dialog");
    assert!(!fixture.drawer_open(cx));
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.wait("thread-drawer-panel", true, cx);
    fixture.tap(fixture.of_machine("lead-of-{id}"), cx);
    rename_from(&fixture, SharedString::from(format!("thread-{id}")).into(), "Once closed", "From the list", cx);
    fixture.wait_until("the listed thread is renamed", || titled("From the list"), cx);
}

#[gpui_kit::test]
fn the_drawer_asks_before_closing_a_thread_whose_agent_is_at_work(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some()));
    let id = watcher.thread_id().clone();
    let key = |list: &'static str| ElementId::NamedChild(ElementId::from(list).into(), format!("{}/{}", fixture.profile.id, id).into());
    fixture.pan(8., 100., 0., TouchPhase::Ended, cx);
    fixture.wait(key("drawer-close-thread"), false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.tap(key("drawer-close-thread"), cx);
    fixture.wait("still-running", false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.tap("cancel", cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.wait("still-running", true, cx);
    assert!(fixture.shows(&key("active-threads"), cx));
    fixture.tap(key("drawer-close-thread"), cx);
    fixture.wait("still-running", false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.tap("ok", cx);
    fixture.wait(key("closed-threads"), false, cx);
    let dir = fixture.the_project_named(PROJECT).dir.to_string_lossy().into_owned();
    fixture.wait_until("the thread closes and its agent stops", || {
        fixture.threads_in(&dir).iter().any(|thread| thread.id == id && thread.active_at_ms == Some(0) && thread.status == loft_protocol::ThreadStatus::Idle)
    }, cx);
}

#[gpui_kit::test]
fn a_thread_leaves_the_drawer_before_its_machine_answers(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some()));
    let id = watcher.thread_id().clone();
    let key = |list: &'static str| ElementId::NamedChild(ElementId::from(list).into(), format!("{}/{}", fixture.profile.id, id).into());
    fixture.pan(8., 100., 0., TouchPhase::Ended, cx);
    fixture.wait(key("drawer-close-thread"), false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    let answer = fixture.machine.hold_next(CLOSE_CHAT_THREAD);
    fixture.tap(key("drawer-close-thread"), cx);
    fixture.wait(key("active-threads"), true, cx);
    fixture.wait_until("the machine is asked", || fixture.machine.received_held(CLOSE_CHAT_THREAD), cx);
    assert!(!fixture.shows(&key("active-threads"), cx) && !fixture.shows(&"still-running".into(), cx));

    // Its agent is at work: it comes back with the question.
    answer.notify_one();
    fixture.wait("still-running", false, cx);
    fixture.wait(key("active-threads"), false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    let answer = fixture.machine.hold_next(CLOSE_CHAT_THREAD);
    fixture.tap("ok", cx);
    fixture.wait(key("closed-threads"), false, cx);
    let dir = fixture.the_project_named(PROJECT).dir.to_string_lossy().into_owned();
    let closed = || fixture.threads_in(&dir).iter().any(|thread| thread.id == id && thread.active_at_ms == Some(0));
    assert!(!closed(), "the thread closed before the machine answered");
    answer.notify_one();
    fixture.wait_until("the thread closes", closed, cx);
    assert!(!fixture.shows(&key("active-threads"), cx));
}

#[gpui_kit::test]
fn the_drawer_closes_a_thread_with_the_one_it_started(cx: &mut TestAppContext) {
    close_with_the_one_it_started(false, cx);
}

#[gpui_kit::test]
fn the_drawer_asks_before_closing_a_thread_over_one_at_work_it_started(cx: &mut TestAppContext) {
    close_with_the_one_it_started(true, cx);
}

/// Close a thread and the one its agent started, asked first only when that one is `at_work`.
fn close_with_the_one_it_started(at_work: bool, cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let dir = fixture.the_project_named(PROJECT).dir.to_string_lossy().into_owned();
    let host = fixture.machine.host();
    let parent = fixture.runtime.block_on(host.draft_thread(dir.clone(), None, "Parent")).unwrap();
    let (desktop, _events) = fixture.runtime.block_on(agent_chat_connect::connect(&host.place(), loft_protocol::ClientKind::LocalUi, "test")).unwrap();
    let open = loft_protocol::Request::SetThreadActive { thread_id: parent.clone(), activity: loft_protocol::ThreadActivity::Open, stop: false };
    fixture.runtime.block_on(desktop.request(open)).unwrap();
    let child = started_by(&fixture, &parent, dir.clone(), None, "Child");
    if at_work {
        let ask = loft_protocol::Request::Enqueue { thread_id: child.clone(), text: "Ask a test question".into(), attachments: Vec::new() };
        fixture.runtime.block_on(desktop.request(ask)).unwrap();
        let waits = || fixture.threads_in(&dir).iter().any(|thread| thread.id == child && thread.status == loft_protocol::ThreadStatus::WaitingApproval);
        fixture.wait_until("the agent it started waits for an answer", waits, cx);
    }
    let machine = fixture.profile.id.clone();
    let closed = || fixture.threads_in(&dir).into_iter().filter(|thread| [&parent, &child].contains(&&thread.id) && thread.active_at_ms == Some(0)).count();
    fixture.pan(8., 100., 0., TouchPhase::Ended, cx);
    fixture.wait(active_row(&machine, &child), false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    let close = ElementId::NamedChild(ElementId::from("drawer-close-thread").into(), format!("{machine}/{parent}").into());
    fixture.tap(close, cx);
    if at_work {
        fixture.wait("still-running", false, cx);
        assert_eq!(closed(), 0, "a thread closed before the user agreed");
        cx.executor().advance_clock(Duration::from_secs(1));
        fixture.tap("ok", cx);
    }
    fixture.wait(active_row(&machine, &parent), true, cx);
    fixture.wait(active_row(&machine, &child), true, cx);
    assert_eq!(closed(), 2);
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
            thread_id: thread_id.clone(), activity: loft_protocol::ThreadActivity::Close, stop: false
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
    fixture.wait("reopen-thread", false, cx);
    fixture.settle(cx);
    assert!(!fixture.shows(&"composer-card".into(), cx));
    let is_open = || fixture.threads_in(&dir).iter().any(|t| t.id == ids[0] && t.active_at_ms.is_some_and(|at| at > 0));
    assert!(!is_open(), "choosing a closed thread reopened it");
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.wait("thread-drawer-panel", true, cx);
    fixture.tap("reopen-thread", cx);
    fixture.wait_until("the selected draft reopened on its host", is_open, cx);
    fixture.wait("reopen-thread", true, cx);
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
    // The machine lists it on another branch than when the phone opened it.
    let project = RemoteProjectInfo { detail: "left".into(), ..fixture.the_project_named(PROJECT) };
    let dir = project.dir.to_string_lossy().into_owned();
    let chat = ChatKey::project(&fixture.profile.id, &project);
    let host = fixture.machine.host();
    let (desktop, _events) = fixture.runtime.block_on(agent_chat_connect::connect(&host.place(), loft_protocol::ClientKind::LocalUi, "test")).unwrap();
    let open = |thread_id| {
        fixture.runtime.block_on(desktop.request(Request::SetThreadActive { thread_id, activity: ThreadActivity::Open, stop: false })).unwrap();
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
        let inset = gpui_kit::px(14. + 4.).scale(window.scale_factor());
        assert_eq!(first.bounds.left() - button.left(), inset, "the dots stand their padding away from what the round end takes");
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
    assert_eq!(chats.borrow().shown(&chat), Some(ids[0].clone()));
    assert_eq!(fixture.machine.calls("OpenChat"), calls);
    assert_eq!(fixture.phone.read_with(cx, |phone, _| phone.screens.len()), 2);
}

/// Wait until the button of the active threads is called `expected`.
#[track_caller]
fn wait_for_label(fixture: &Fixture, expected: &str, cx: &mut TestAppContext) {
    let deadline = Instant::now() + PATIENCE;
    loop {
        cx.run_until_parked();
        let label = cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("active-threads").and_then(|button| button.label().map(str::to_owned))
        }).unwrap();
        if label.as_deref() == Some(expected) {
            break;
        }
        assert!(Instant::now() < deadline, "expected {expected}, got {label:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui_kit::test]
fn the_dots_button_and_the_drawer_load_while_the_machine_is_reached_again(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    fixture.wait("request-dismiss", false, cx);
    fixture.tap("request-dismiss", cx);
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.tap(fixture.conversation(), cx);
    wait_for_label(&fixture, "Switch threads (1 active)", cx);
    fixture.machine.hang_up();
    fixture.wait_connection("unreachable", |connection| matches!(connection, Connection::Unreachable { .. }), cx);
    wait_for_label(&fixture, "Switch threads (0 active, loading)", cx);
    fixture.tap("active-threads", cx);
    let loading = ElementId::from(("drawer-loading", 0usize));
    fixture.wait(loading.clone(), false, cx);
    cx.executor().advance_clock(Duration::from_secs(2));
    wait_for_label(&fixture, "Switch threads (1 active)", cx);
    fixture.wait(loading, true, cx);
    assert!(fixture.drawer_open(cx));
}

/// The drawer stops saying that it connects to a machine that stays off, and says so no more
/// while it is tried again now and then.
#[gpui_kit::test]
fn the_drawer_loads_until_the_machine_stays_away(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let loading = ElementId::from(("drawer-loading", 0usize));
    fixture.pan(8., 100., 0., TouchPhase::Ended, cx);
    fixture.wait("thread-drawer-panel", false, cx);
    fixture.machine.set_off(true);
    fixture.wait(loading.clone(), false, cx);
    cx.executor().advance_clock(Duration::from_secs(2));
    fixture.wait(loading.clone(), true, cx);
    for _ in 0..10 {
        cx.executor().advance_clock(Duration::from_secs(4));
        cx.run_until_parked();
        assert!(!fixture.shows(&loading, cx), "it connects again to a machine that stays off");
    }
    assert!(fixture.drawer_open(cx));
}

/// The phone lists no machine behind one it lost, while the chat there is still being reached.
#[gpui_kit::test]
fn the_dots_button_loads_while_the_machine_its_chat_is_reached_through_is_lost(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let (behind, second) = connect_behind(&fixture, cx);
    fixture.tap("request-dismiss", cx);
    let thread = fixture.runtime.block_on(Watcher::of(behind.host())).thread_id().clone();
    fixture.tap(SharedString::from(format!("{second}-project-0")), cx);
    fixture.tap(SharedString::from(format!("thread-{thread}")), cx);
    wait_for_label(&fixture, "Switch threads (2 active)", cx);

    fixture.machine.hang_up();
    fixture.wait_connection("unreachable", |connection| matches!(connection, Connection::Unreachable { .. }), cx);
    wait_for_label(&fixture, "Switch threads (0 active, loading)", cx);

    cx.executor().advance_clock(Duration::from_secs(2));
    until_threads_known(&fixture, &second, cx);
    wait_for_label(&fixture, "Switch threads (2 active)", cx);
}

#[gpui_kit::test]
fn the_drawer_follows_a_remote_approval_without_opening_a_chat(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some()));
    let row = ElementId::NamedChild(ElementId::from("active-threads").into(), format!("{}/{}", fixture.profile.id, watcher.thread_id()).into());
    fixture.pan(8., 100., 0., TouchPhase::Ended, cx);
    fixture.wait(row.clone(), false, cx);
    let id = watcher.thread_id().clone();
    let status = |cx: &mut TestAppContext| {
        fixture.phone.read_with(cx, |phone, cx| {
            let store = phone.agents.read(cx).store(&fixture.profile.id)?.read(cx);
            store.workspace.threads.iter().find(|thread| thread.id == id).map(|thread| thread.status)
        })
    };
    assert_eq!(status(cx), Some(loft_protocol::ThreadStatus::WaitingApproval));
    fixture.runtime.block_on(watcher.decide(loft_protocol::DecisionKind::Deny));
    until("the drawer hears that the turn ended", cx, |cx| status(cx) == Some(loft_protocol::ThreadStatus::Idle));
    fixture.wait(row, false, cx);
    assert!(fixture.drawer_open(cx));
    assert_eq!(fixture.machine.calls("OpenChat"), 1);
    assert!(fixture.back(cx));
    assert!(!fixture.drawer_open(cx));
}

/// A thread of the folder `dir` that the agent of `parent` started, active, its draft `text`.
fn started_by(fixture: &Fixture, parent: &ThreadId, dir: String, binding: Option<IdeBinding>, text: &str) -> ThreadId {
    let host = fixture.machine.host();
    let id = fixture.runtime.block_on(host.draft_thread(dir, binding, text)).unwrap();
    let (desktop, _events) = fixture.runtime.block_on(agent_chat_connect::connect(&host.place(), loft_protocol::ClientKind::LocalUi, "test")).unwrap();
    let parent = loft_protocol::Request::SetThreadParent { thread_id: id.clone(), parent: parent.clone() };
    fixture.runtime.block_on(desktop.request(parent)).unwrap();
    let open = loft_protocol::Request::SetThreadActive { thread_id: id.clone(), activity: loft_protocol::ThreadActivity::Open, stop: false };
    fixture.runtime.block_on(desktop.request(open)).unwrap();
    id
}

/// Where the row `child` stands: under `parent` and set in from it.
fn check_branch(fixture: &Fixture, parent: impl Into<ElementId>, child: impl Into<ElementId>, cx: &mut TestAppContext) {
    let (parent, child) = (parent.into(), child.into());
    fixture.wait(child.clone(), false, cx);
    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        let (parent, child) = (window.find(parent).bounds(), window.find(child).bounds());
        assert!(child.top() >= parent.bottom() && child.left() > parent.left(), "{child:?} is not on a branch under {parent:?}");
        assert!(child.right() <= window.viewport_size().width);
    }).unwrap();
}

#[gpui_kit::test]
fn a_thread_an_agent_started_is_on_a_branch_under_the_one_that_did(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let project = fixture.the_project_named(PROJECT);
    let dir = project.dir.to_string_lossy().into_owned();
    let parent = fixture.runtime.block_on(Watcher::of(fixture.machine.host())).thread_id().clone();
    let child = started_by(&fixture, &parent, dir.clone(), None, "Child");
    let grandchild = started_by(&fixture, &child, dir, None, "Grandchild");
    let machine = fixture.profile.id.clone();
    fixture.pan(8., 100., 0., TouchPhase::Ended, cx);
    check_branch(&fixture, active_row(&machine, &parent), active_row(&machine, &child), cx);
    check_branch(&fixture, active_row(&machine, &child), active_row(&machine, &grandchild), cx);
    assert!(fixture.back(cx));
    cx.executor().advance_clock(Duration::from_secs(1));

    fixture.ask(Ask::Project { machine, project }, cx);
    let row = |thread: &ThreadId| SharedString::from(format!("thread-{thread}"));
    check_branch(&fixture, row(&parent), row(&child), cx);
    check_branch(&fixture, row(&child), row(&grandchild), cx);
    fixture.tap(row(&grandchild), cx);
    fixture.wait("model-picker", false, cx);
}

/// In a thread an agent started, the header's button goes up to the one that did, until the
/// first one, which has Back to the list.
#[gpui_kit::test]
fn a_thread_an_agent_started_goes_up_to_its_parent(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let project = fixture.the_project_named(PROJECT);
    let chat = ChatKey::project(&fixture.profile.id, &project);
    let dir = project.dir.to_string_lossy().into_owned();
    let parent = fixture.runtime.block_on(Watcher::of(fixture.machine.host())).thread_id().clone();
    let child = started_by(&fixture, &parent, dir.clone(), None, "Child");
    let grandchild = started_by(&fixture, &child, dir, None, "Grandchild");
    let shown = |cx: &mut TestAppContext| fixture.phone.read_with(cx, |phone, cx| phone.fleet().read(cx).chats().borrow().shown(&chat));
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project }, cx);
    fixture.wait("chat-back", false, cx);
    fixture.tap(SharedString::from(format!("thread-{grandchild}")), cx);
    fixture.wait("chat-parent", false, cx);
    assert!(!fixture.shows(&"chat-back".into(), cx));
    fixture.tap("chat-parent", cx);
    until("the child shows", cx, |cx| shown(cx).as_ref() == Some(&child));
    fixture.tap("chat-parent", cx);
    until("the parent shows", cx, |cx| shown(cx).as_ref() == Some(&parent));
    fixture.wait("chat-parent", true, cx);
    fixture.tap("chat-back", cx);
    fixture.wait(SharedString::from(format!("thread-{parent}")), false, cx);
    fixture.wait("chat-back", false, cx);
}

/// A thread of a project that the Lead's agent started goes up to the Lead's chat.
#[gpui_kit::test]
fn a_thread_the_lead_started_goes_up_to_the_lead(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let project = fixture.the_project_named(PROJECT);
    let home = fixture.machine.home().to_string_lossy().into_owned();
    let lead = fixture.runtime.block_on(fixture.machine.host().draft_thread(home, None, "Plan")).unwrap();
    let child = started_by(&fixture, &lead, project.dir.to_string_lossy().into_owned(), None, "Child");
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project }, cx);
    fixture.tap(SharedString::from(format!("thread-{child}")), cx);
    fixture.tap("chat-parent", cx);
    until("the Lead's chat shows", cx, |cx| matches!(fixture.last(cx), Some(Place::Lead { .. })));
    fixture.wait("model-picker", false, cx);
    fixture.wait("chat-back", false, cx);
}

#[gpui_kit::test]
fn closing_a_new_thread_goes_back_to_the_one_used_last_and_not_to_its_child(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let project = fixture.the_project_named(PROJECT);
    let dir = project.dir.to_string_lossy().into_owned();
    let machine = fixture.profile.id.clone();
    let chat = ChatKey::project(&machine, &project);
    let shown = |cx: &mut TestAppContext| fixture.phone.read_with(cx, |phone, cx| phone.fleet().read(cx).chats().borrow().shown(&chat));
    let parent = fixture.runtime.block_on(Watcher::of(fixture.machine.host())).thread_id().clone();
    fixture.open_with_the_scripted_agent(project, cx);
    fixture.tap(SharedString::from(format!("thread-{parent}")), cx);
    fixture.wait("model-picker", false, cx);
    assert!(fixture.back(cx));
    fixture.tap("new-thread", cx);
    fixture.wait("input-state", false, cx);
    let new = shown(cx).unwrap();
    assert_ne!(new, parent);
    let child = started_by(&fixture, &parent, dir, None, "Child");

    fixture.pan(8., 100., 0., TouchPhase::Ended, cx);
    fixture.wait(active_row(&machine, &child), false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.tap(ElementId::NamedChild(ElementId::from("drawer-close-thread").into(), format!("{machine}/{new}").into()), cx);
    fixture.wait(active_row(&machine, &new), true, cx);
    fixture.settle(cx);
    assert_eq!(shown(cx), Some(parent));
}

#[gpui_kit::test]
fn artifacts_lists_the_threads_the_agent_started_and_opens_a_closed_one(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let project = fixture.the_project_named(PROJECT);
    let chat = ChatKey::project(&fixture.profile.id, &project);
    let parent = fixture.runtime.block_on(Watcher::of(fixture.machine.host())).thread_id().clone();
    let child = started_by(&fixture, &parent, project.dir.to_string_lossy().into_owned(), None, "Child");
    fixture.runtime.block_on(fixture.machine.host().close(child.0.clone(), false)).unwrap();
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project }, cx);
    fixture.tap(SharedString::from(format!("thread-{parent}")), cx);
    fixture.tap("thread-work", cx);
    fixture.tap(SharedString::from(format!("work-thread-{child}")), cx);
    let shown = |cx: &mut TestAppContext| fixture.phone.read_with(cx, |phone, cx| phone.fleet().read(cx).chats().borrow().shown(&chat));
    until("the child shows", cx, |cx| shown(cx).as_ref() == Some(&child));
}

#[gpui_kit::test]
fn a_lead_s_artifacts_open_a_thread_it_started_in_a_project(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let project = fixture.the_project_named(PROJECT);
    let home = fixture.machine.home().to_string_lossy().into_owned();
    let lead = fixture.runtime.block_on(fixture.machine.host().draft_thread(home.clone(), None, "Plan")).unwrap();
    let bound = fixture.draft_in(&project, "Bound");
    let binding = fixture.threads_in(&project.dir.to_string_lossy()).into_iter().find(|thread| thread.id == bound).unwrap().ide_binding.map(|binding| IdeBinding { request_id: "child".into(), ..binding });
    let child = started_by(&fixture, &lead, project.dir.to_string_lossy().into_owned(), binding, "Child");
    fixture.ask(Ask::Lead { machine: fixture.profile.id.clone(), home }, cx);
    fixture.tap(SharedString::from(format!("thread-{lead}")), cx);
    fixture.tap("thread-work", cx);
    fixture.tap(SharedString::from(format!("work-thread-{child}")), cx);
    until("the project's chat shows", cx, |cx| matches!(fixture.last(cx), Some(Place::Project { project: shown, .. }) if shown.path == project.path));
    let chat = ChatKey::project(&fixture.profile.id, &project);
    until("the child shows", cx, |cx| fixture.phone.read_with(cx, |phone, cx| phone.fleet().read(cx).chats().borrow().shown(&chat)).as_ref() == Some(&child));
}
