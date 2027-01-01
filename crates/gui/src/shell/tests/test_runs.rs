//! The project's test runs in the right panel.

use code_code_core::handle::WorkspaceHandle;
use code_code_core::workspace::TestRunEnd;
use gpui_kit::TestAppContext;

use super::Fixture;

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
