//! The network's button on the start page, and the graph it opens.

use gpui_kit::{TouchDragEvent, point, px, size};

use super::*;
use crate::scripted::machine::LAPTOP;

/// The circle of the laptop, which the scripted machine says is connected to it.
fn laptop() -> SharedString {
    SharedString::from(format!("network-machine-parent {LAPTOP}"))
}

/// What the network's button is called now.
fn button(fixture: &Fixture, cx: &mut TestAppContext) -> String {
    fixture.wait("network-button", false, cx);
    cx.update_window(fixture.window, |_, window, _| window.find("network-button").label().unwrap().to_owned()).unwrap()
}

#[track_caller]
fn wait_button(fixture: &Fixture, expected: &str, cx: &mut TestAppContext) {
    let deadline = Instant::now() + PATIENCE;
    while button(fixture, cx) != expected {
        assert!(Instant::now() < deadline, "the button says {:?}, not {expected:?}", button(fixture, cx));
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn bounds(fixture: &Fixture, id: impl Into<ElementId>, cx: &mut TestAppContext) -> Bounds<Pixels> {
    let id = id.into();
    fixture.wait(id.clone(), false, cx);
    cx.update_window(fixture.window, |_, window, _| window.find(id).bounds()).unwrap()
}

#[gpui_kit::test]
fn a_parent_of_a_machine_is_counted_and_blocked_from_the_phone(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    VisualTestContext::from_window(fixture.window, cx).simulate_resize(size(px(360.), px(640.)));
    wait_button(&fixture, &code_code_view_ui::network::described(1), cx);
    fixture.tap("network-button", cx);
    fixture.finish_page_entrance(cx);
    fixture.tap(laptop(), cx);
    assert!(bounds(&fixture, "network-menu", cx).right() <= px(360.));
    fixture.tap(("network-block", 1usize), cx);
    fixture.wait("network-blocked", false, cx);
    assert!(fixture.shows(&laptop().into(), cx), "its connection is blocked, not the laptop");
    fixture.tap(("network-unblock", 0usize), cx);
    fixture.wait("network-blocked", true, cx);
    assert!(fixture.back(cx));
    wait_button(&fixture, &code_code_view_ui::network::described(0), cx);
}

#[gpui_kit::test]
fn a_circle_follows_the_finger_and_stays_where_it_was_put(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    VisualTestContext::from_window(fixture.window, cx).simulate_resize(size(px(360.), px(640.)));
    fixture.tap("network-button", cx);
    fixture.finish_page_entrance(cx);
    let from = bounds(&fixture, laptop(), cx).center();
    let to = from + point(px(40.), px(30.));
    cx.update_window(fixture.window, |_, window, cx| {
        for (phase, position) in [(TouchPhase::Started, from), (TouchPhase::Moved, to), (TouchPhase::Ended, to)] {
            window.dispatch_event(PlatformInput::TouchDrag(TouchDragEvent { phase, start_position: from, position }), cx);
        }
    })
    .unwrap();
    assert_eq!(bounds(&fixture, laptop(), cx).center(), to);
    assert!(!fixture.shows(&"network-menu".into(), cx), "a drag is no tap");

    let fixture = fixture.restart(cx);
    fixture.tap("network-button", cx);
    fixture.finish_page_entrance(cx);
    assert_eq!(bounds(&fixture, laptop(), cx).center(), to, "the phone forgot where its circles are");
}
