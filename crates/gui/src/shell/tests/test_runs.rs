//! The project's test runs in the right panel.

use code_code_core::handle::WorkspaceHandle;
use code_code_core::plugin::Plugins;
use code_code_core::workspace::TestRunEnd;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext};

use super::Fixture;
use super::program::ProgramPlugin;

#[cfg(unix)]
#[gpui_kit::test]
fn a_run_shows_in_its_tab_and_runs_again_from_there(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let current = fixture.ide.read().current().unwrap();
    let WorkspaceHandle::Local { workspace, .. } = current else {
        panic!("the project is of this engine");
    };
    assert!(!fixture.shows("right-tab-Tests", cx));
    workspace.update(|workspace| workspace.run_tests(Some("echo one; exit 3"))).unwrap();
    fixture.click("right-tab-Tests", cx);
    fixture.until("the run ended", cx, |_, _| workspace.read().test_runs()[0].end() == Some(&TestRunEnd::Failed(Some(3))));
    fixture.click("tests-again", cx);
    fixture.until("the tests ran again", cx, |_, _| {
        let workspace = workspace.read();
        workspace.test_runs().len() == 2 && workspace.test_runs()[1].end().is_some()
    });
    let first = workspace.read().test_runs()[0].id();
    fixture.wait(format!("test-run-{first}"), false, cx);
}

/// Run what row `ix` of the tests shows, with the button that shows under the mouse.
fn run_row(fixture: &Fixture, ix: usize, cx: &mut TestAppContext) {
    cx.update_window(fixture.window, |_, window, cx| window.hover(("test-row", ix), cx)).unwrap();
    fixture.click(("run-test-row", ix), cx);
}

#[gpui_kit::test]
fn the_tests_are_found_when_their_tab_opens_and_run_by_group_or_alone(cx: &mut TestAppContext) {
    let fixture = Fixture::with_plugins(Plugins::new(vec![Box::new(ProgramPlugin)], vec![]), cx);
    let WorkspaceHandle::Local { workspace, .. } = fixture.ide.read().current().unwrap() else {
        panic!("the project is of this engine");
    };
    let commands = || workspace.read().test_runs().iter().map(|run| run.command().to_string()).collect::<Vec<_>>();
    assert!(workspace.read().found_tests().is_empty());
    fixture.click("right-tab-Tests", cx);
    fixture.wait("tests-found", false, cx);
    run_row(&fixture, 0, cx);
    fixture.until("the group runs", cx, |_, _| commands() == ["echo all but only adds removes"]);
    // The group opens over its tests.
    fixture.click(("test-row", 0usize), cx);
    // A test that did not run has a tab too, which runs it.
    fixture.click(("test-row", 1usize), cx);
    fixture.click("run-test", cx);
    fixture.until("the test of the tab runs", cx, |_, _| commands().last().is_some_and(|command| command == "echo all but only adds"));
    run_row(&fixture, 2, cx);
    fixture.until("the test runs", cx, |_, _| commands().last().is_some_and(|command| command == "echo all but only removes"));
    fixture.click("run-tests", cx);
    fixture.until("all run", cx, |_, _| commands().last().is_some_and(|command| command == "echo all"));
}
