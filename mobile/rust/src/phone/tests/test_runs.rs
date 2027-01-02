//! A project's tests, on its Run page.

use super::*;

/// How many tests the scripted project has.
const TESTS: usize = 5;

/// The scripted project, on the tests of its Run page.
fn on_the_tests(cx: &mut TestAppContext) -> Fixture {
    let fixture = Fixture::for_navigation(cx);
    let project = fixture.the_project_named(PROJECT);
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project }, cx);
    fixture.open_page("run", cx);
    fixture.wait("start", false, cx);
    fixture.tap("show-tests", cx);
    fixture.wait("run-tests", false, cx);
    fixture
}

/// The tests are found without running, run, and the one that failed opens with where it failed
/// and runs again alone.
#[gpui_kit::test]
fn the_tests_are_found_and_run_and_one_opens_on_its_screen(cx: &mut TestAppContext) {
    let fixture = on_the_tests(cx);
    fixture.tap("find-tests", cx);
    fixture.wait("all-tests", false, cx);
    fixture.tap("run-tests", cx);
    fixture.wait("test-run-shown", false, cx);
    assert!(!fixture.shows(&"tests-under-way".into(), cx), "the run itself shows");
    fixture.tap("show-run", cx);
    fixture.wait("tests-under-way", false, cx);
    fixture.tap("show-tests", cx);
    // The scripted run ends one test more at each look, and the page looks again each second.
    for _ in 0..TESTS {
        fixture.settle(cx);
        cx.executor().advance_clock(Duration::from_secs(1));
    }
    fixture.wait("tests-again", false, cx);
    assert_eq!(fixture.machine.calls("run_tests"), 1);

    fixture.tap("test-run-output", cx);
    fixture.wait("test-output", false, cx);
    fixture.back(cx);
    // The first row is that of the tests that failed.
    fixture.tap(("test-row", 1usize), cx);
    fixture.wait("test-details", false, cx);
    fixture.tap("test-place", cx);
    fixture.wait("test-details", true, cx);
    fixture.back(cx);
    fixture.tap("run-test", cx);
    fixture.wait("other-test-runs", false, cx);
    assert_eq!(fixture.machine.calls("run_tests"), 2);
}

/// A run on a test machine offers to delete the copy it left there, once it ended.
#[gpui_kit::test]
fn the_copy_left_on_a_test_machine_is_deleted_from_the_run_s_row(cx: &mut TestAppContext) {
    let fixture = on_the_tests(cx);
    fixture.tap("tests-machine", cx);
    fixture.tap(("sheet-action", 1usize), cx);
    fixture.wait_until("the machine chosen", || fixture.machine.calls("choose_test_machine") == 1, cx);
    fixture.tap("run-tests", cx);
    fixture.wait("test-run-shown", false, cx);
    assert!(!fixture.shows(&"test-run-free-up".into(), cx), "the run uses the copy");
    for _ in 0..TESTS {
        fixture.settle(cx);
        cx.executor().advance_clock(Duration::from_secs(1));
    }
    fixture.wait("test-run-free-up", false, cx);
    fixture.tap("test-run-free-up", cx);
    fixture.wait("test-run-free-up", true, cx);
    assert_eq!(fixture.machine.calls("delete_test_copy"), 1);
    fixture.wait("tests-again", false, cx);
}

#[gpui_kit::test]
fn a_command_that_tests_the_project_is_added_and_removed(cx: &mut TestAppContext) {
    let fixture = on_the_tests(cx);
    fixture.tap("tests-commands", cx);
    fixture.tap("add-tests-command", cx);
    fixture.wait("tests-command", false, cx);
    fixture.type_text("cargo test -p api", cx);
    cx.update_window(fixture.window, |_, window, cx| window.press("enter", cx)).unwrap();
    fixture.wait_until("the command added", || fixture.machine.calls("choose_test_command") == 1, cx);
    fixture.tap("tests-commands", cx);
    fixture.tap("remove-tests-command-1", cx);
    fixture.wait("remove-tests-command-1", true, cx);
    fixture.wait("tests-command-0", false, cx);
}
