//! What a finger's momentum scrolls, and what it leaves alone.

use super::*;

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

/// Under an answer, what ran it is on one row and what it took on the next, neither wider
/// than a phone; both are on one row where they fit.
#[gpui_kit::test]
fn the_footer_of_an_answer_takes_two_rows_only_where_one_is_too_narrow(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let fixture = Fixture::for_navigation(cx);
    cx.simulate_window_resize(fixture.window, size(px(360.), px(780.)));
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some()));
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project: fixture.the_project_named(PROJECT) }, cx);
    fixture.tap(fixture.conversation(), cx);
    fixture.tap("stop", cx);
    let turn = fixture.runtime.block_on(watcher.until(|model| model.turns.last().is_some_and(|turn| turn.status.is_terminal()))).turns.last().unwrap().clone();
    assert_eq!(turn.effort.as_deref(), Some("medium"), "the thread is on Auto, and the agent said what that is");
    let (ended, took) = (SharedString::from(format!("turn-ended-{}", turn.id)), SharedString::from(format!("turn-took-{}", turn.id)));
    fixture.wait(took.clone(), false, cx);
    let groups = |cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        (window.find(ended.clone()).bounds(), window.find(took.clone()).bounds())
    }).unwrap();
    let (words, numbers) = groups(cx);
    assert!(numbers.top() >= words.bottom(), "{numbers:?} is beside {words:?}");
    assert_eq!(numbers.left(), words.left());
    assert!(words.right() <= px(360.) && numbers.right() <= px(360.));

    cx.simulate_window_resize(fixture.window, size(px(800.), px(780.)));
    cx.run_until_parked();
    let (words, numbers) = groups(cx);
    assert!(numbers.left() >= words.right(), "{numbers:?} is not beside {words:?}");
    assert!((numbers.center().y - words.center().y).abs() < px(1.), "{numbers:?} is not level with {words:?}");
}

/// A project's list adds its older threads as its end comes near, where the finger left it.
#[gpui_kit::test]
fn the_list_of_threads_shows_the_older_ones_as_it_scrolls(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let fixture = Fixture::for_navigation(cx);
    cx.simulate_window_resize(fixture.window, size(px(360.), px(480.)));
    let project = fixture.the_project_named(PROJECT);
    let dir = project.dir.to_string_lossy().into_owned();
    let drafts: Vec<ElementId> = (0..70).map(|ix| {
        let id = fixture.runtime.block_on(fixture.machine.host().draft_thread(dir.clone(), None, &format!("Draft {ix}"))).unwrap();
        // The list goes by the millisecond: two threads made in the same one have no order.
        std::thread::sleep(Duration::from_millis(2));
        SharedString::from(format!("thread-{id}")).into()
    }).collect();
    let newest = |ix: usize| &drafts[drafts.len() - 1 - ix];
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project }, cx);
    fixture.wait(newest(29).clone(), false, cx);
    fixture.finish_page_entrance(cx);
    fixture.settle(cx);
    assert!(!fixture.shows(newest(30), cx), "more than a page shows before scrolling");

    let start = fixture.thread_list_top(cx);
    fixture.pan(180., 0., -1500., TouchPhase::Ended, cx);
    fixture.wait(newest(59).clone(), false, cx);
    fixture.settle(cx);
    assert!(!fixture.shows(newest(60), cx), "one swipe near the end added more than a page");
    assert_eq!(fixture.thread_list_top(cx), start - px(1500.), "a page added moved the list");
    fixture.pan(180., 0., -1900., TouchPhase::Ended, cx);
    fixture.wait(newest(69).clone(), false, cx);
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
fn the_machines_scroll_and_keep_their_place_through_a_project(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};

    let fixture = Fixture::for_navigation(cx);
    cx.simulate_window_resize(fixture.window, size(px(360.), px(480.)));
    for ix in 0..6 {
        let machine = Profile { id: new_id(), name: format!("Machine {ix}"), ..fixture.profile.clone() };
        fixture.phone.update(cx, |phone, cx| phone.fleet().update(cx, |fleet, cx| fleet.put(machine, cx))).unwrap();
    }
    fixture.wait(fixture.of_machine("{id}-project-0"), false, cx);
    fixture.finish_page_entrance(cx);
    let first = fixture.of_machine("machine-{id}");
    let top = |cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        window.find(first.clone()).bounds().top()
    }).unwrap();
    let start = top(cx);
    fixture.pan(180., 0., -150., TouchPhase::Ended, cx);
    let scrolled = top(cx);
    assert!(scrolled < start, "the machines don't scroll");

    fixture.ask(Ask::AddMachine, cx);
    fixture.wait("add", false, cx);
    assert!(fixture.back(cx));
    fixture.wait("add-machine", false, cx);
    fixture.finish_page_entrance(cx);
    assert_eq!(top(cx), scrolled, "Back lost the place in the list");
}

#[gpui_kit::test]
fn the_agent_handoff_wraps_on_a_phone_and_fits_one_line_on_a_tablet(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    use loft_protocol::{HandoffStrategy, ItemBody};

    let fixture = Fixture::for_navigation(cx);
    cx.simulate_window_resize(fixture.window, size(px(360.), px(780.)));
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project: fixture.the_project_named(PROJECT) }, cx);
    fixture.tap(fixture.conversation(), cx);
    fixture.tap("stop", cx);
    fixture.wait("stop", true, cx);
    fixture.finish_page_entrance(cx);
    let thread = fixture.phone.read_with(cx, |phone, cx| {
        let (_, project) = phone.shown_project().unwrap();
        project.read(cx).chat_store().unwrap().read(cx).selected_thread().unwrap()
    });
    let id = thread.update(cx, |thread, cx| {
        let model = thread.model.as_mut().unwrap();
        let item = model.items.iter_mut().rev().find(|item| matches!(item.body, ItemBody::UserMessage { .. })).unwrap();
        item.body = ItemBody::Handoff {
            from_harness: HarnessId(HarnessId::CODEX.into()),
            from_model: Some("GPT-6.3 Astra".into()),
            to_harness: HarnessId::claude(),
            to_model: Some("Claude Opus 5.6".into()),
            strategy: HandoffStrategy::Full,
            selected_items: 1,
            omitted_items: 0,
            delivery: None,
            text: "Summary".into(),
        };
        let id = item.id.clone();
        thread.toggle(id.clone(), true, cx);
        thread.reveal(id.clone(), cx);
        id
    });
    let row = SharedString::from(format!("handoff-{id}"));
    fixture.wait(row.clone(), false, cx);
    let bounds = |cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        window.find(row.clone()).bounds()
    }).unwrap();
    let phone = bounds(cx);
    cx.simulate_window_resize(fixture.window, size(px(800.), px(780.)));
    cx.run_until_parked();
    let tablet = bounds(cx);
    assert!(phone.size.height > tablet.size.height, "{phone:?} vs {tablet:?}");
    fixture.tap(row.clone(), cx);
    assert!(thread.read_with(cx, |thread, _| thread.is_expanded(&id, false)));
}
