//! The network's button in the title bar, and the graph it opens.

use code_code_core::events::FrontendId;
use code_code_core::plugin::remote::{Caller, Connection};
use gpui_kit::{Bounds, Pixels, Point, point, px};

use super::lead::Stub;
use super::*;

const HERE: &str = "network-machine-";
const LAPTOP: &str = "network-machine-parent laptop";
const BUILDBOX: &str = "network-machine-buildbox";

/// The laptop connects to the machine the window of `fixture` shows, which added `buildbox`;
/// the graph is open. Returns what the laptop's connection is known by.
fn with_a_parent(fixture: &Fixture, cx: &mut TestAppContext) -> FrontendId {
    let connected = FrontendId::next();
    let laptop = Caller { identity: Some("laptop".to_owned()), ..Caller::named("me@laptop") };
    fixture.ide.update(|ide| {
        assert!(ide.client_connected(connected, laptop, None));
        ide.add_machine("ssh", Stub::new("buildbox", Connection::Online));
    });
    fixture.click("network", cx);
    fixture.wait(BUILDBOX, false, cx);
    connected
}

fn bounds(fixture: &Fixture, id: impl Into<ElementId>, cx: &mut TestAppContext) -> Bounds<Pixels> {
    let id = id.into();
    fixture.wait(id.clone(), false, cx);
    cx.update_window(fixture.window, |_, window, _| window.find(id).bounds()).unwrap()
}

fn drag(fixture: &Fixture, id: &str, by: Point<Pixels>, cx: &mut TestAppContext) {
    let from = bounds(fixture, id.to_owned(), cx).center();
    cx.update_window(fixture.window, |_, window, cx| window.drag(from, from + by, cx)).unwrap();
}

#[gpui_kit::test]
fn a_machine_dragged_takes_its_projects_along_and_stays_where_it_was_put(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let laptop = with_a_parent(&fixture, cx);
    let project = format!("network-project-:{}", fixture.app.display());
    let (machine, beside) = (bounds(&fixture, HERE, cx).center(), bounds(&fixture, project.clone(), cx).center());
    let by = point(px(40.), px(-30.));
    drag(&fixture, HERE, by, cx);
    assert_eq!((bounds(&fixture, HERE, cx).center(), bounds(&fixture, project.clone(), cx).center()), (machine + by, beside + by));

    drag(&fixture, &project, by, cx);
    assert_eq!((bounds(&fixture, HERE, cx).center(), bounds(&fixture, project, cx).center()), (machine + by, beside + by * 2.));

    let added = bounds(&fixture, BUILDBOX, cx);
    fixture.ide.update(|ide| ide.client_gone(laptop));
    fixture.wait(LAPTOP, true, cx);
    assert_eq!(bounds(&fixture, BUILDBOX, cx), added, "a machine moved when another left");

    fixture.click("network-close", cx);
    fixture.wait(HERE, true, cx);
    fixture.click("network", cx);
    assert_eq!(bounds(&fixture, HERE, cx).center(), machine + by, "the graph forgot where its circles are");
}

#[gpui_kit::test]
fn a_click_on_a_parent_offers_to_block_it_and_the_graph_to_unblock_it(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    with_a_parent(&fixture, cx);
    fixture.click(BUILDBOX, cx);
    assert!(!fixture.shows(("network-block", 0usize), cx), "a machine added here is no parent");
    fixture.click(LAPTOP, cx);
    assert!(fixture.shows(("network-remove", 0usize), cx));
    fixture.click(("network-block", 0usize), cx);
    fixture.wait(("network-unblock", 0usize), false, cx);
    assert_eq!(fixture.ide.read().callers().unwrap().blocked.len(), 1);
    fixture.click(("network-unblock", 0usize), cx);
    fixture.wait(("network-unblock", 0usize), true, cx);
    assert!(fixture.ide.read().callers().unwrap().blocked.is_empty());

    fixture.click(("network-panel-block", 0usize), cx);
    fixture.wait(("network-unblock", 0usize), false, cx);
    assert_eq!(fixture.ide.read().callers().unwrap().blocked[0].caller.computer, "me@laptop");
}
