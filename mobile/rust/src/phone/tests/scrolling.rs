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
