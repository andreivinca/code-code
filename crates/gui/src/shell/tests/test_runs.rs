//! The project's test runs in the right panel.

use code_code_chat::test_runs::{TestsOn, start};
use code_code_core::events::Event;
use code_code_core::handle::WorkspaceHandle;
use code_code_core::ide::ProjectsView;
use code_code_core::plugin::Plugins;
use code_code_core::plugin::remote::Connection;
use code_code_core::runtime;
#[cfg(unix)]
use code_code_core::workspace::{TestRunEnd, WorkspaceState as _};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, SharedString, TestAppContext};

use super::Fixture;
use super::lead::{Stub, choose_on_row};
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
    let terminals = workspace.read().terminals().len();
    workspace.update(|workspace| workspace.run_tests(Some("echo one; exit 3"))).unwrap();
    fixture.click("right-tab-Tests", cx);
    fixture.until("the run ended", cx, |_, _| workspace.read().test_runs()[0].end() == Some(&TestRunEnd::Failed(Some(3))));
    // No test could be read, so the output is offered in place of the tests too.
    fixture.click("show-test-output", cx);
    fixture.wait("test-output", false, cx);
    let shown = || workspace.read().docs().active().and_then(|doc| doc.test_output().cloned()).map(|output| (output.id, output.printed));
    assert_eq!(shown(), Some((workspace.read().test_runs()[0].id(), 4)), "it opens with the files");
    assert_eq!(workspace.read().terminals().len(), terminals, "a run opens no terminal");
    fixture.click("tests-again", cx);
    fixture.until("the tests ran again", cx, |_, _| {
        let workspace = workspace.read();
        workspace.test_runs().len() == 2 && workspace.test_runs()[1].end().is_some()
    });
    assert_eq!(shown(), Some((workspace.read().test_runs()[1].id(), 4)), "its tab goes on to the next run");
    // The earlier run has the same buttons as the one shown.
    let first = workspace.read().test_runs()[0].id();
    let earlier = SharedString::from(format!("test-run-{first}"));
    fixture.wait(earlier.clone(), false, cx);
    cx.update_window(fixture.window, |_, window, cx| window.within(earlier).click("test-run-output", cx)).unwrap();
    cx.run_until_parked();
    fixture.wait("test-output", false, cx);
    assert_eq!(shown(), Some((first, 4)), "its button shows its own output");
}

#[cfg(unix)]
#[gpui_kit::test]
fn the_tab_says_that_tests_run_while_another_one_shows(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let WorkspaceHandle::Local { workspace, .. } = fixture.ide.read().current().unwrap() else {
        panic!("the project is of this engine");
    };
    workspace.update(|workspace| workspace.run_tests(Some("sleep 60"))).unwrap();
    fixture.wait("tests-under-way", false, cx);
    assert!(!fixture.shows("run-tests", cx), "the tests do not show");
    let run = workspace.read().test_runs()[0].id();
    workspace.update(|workspace| workspace.stop_test_run(run)).unwrap();
    fixture.wait("tests-under-way", true, cx);
}

/// A machine another one added runs the tests once its menu made it a test machine.
#[gpui_kit::test]
fn the_tests_run_on_the_machine_chosen_in_their_tab(cx: &mut TestAppContext) {
    let fixture = Fixture::with_plugins(Plugins::new(vec![Box::new(ProgramPlugin)], vec![]), cx);
    let WorkspaceHandle::Local { workspace, .. } = fixture.ide.read().current().unwrap() else {
        panic!("the project is of this engine");
    };
    let nested = Stub::new("workpc/buildbox", Connection::Online);
    nested.test_machine.set(Some(false));
    fixture.ide.update(|ide| {
        ide.add_machine("ssh", Stub::new("workpc", Connection::Online));
        ide.add_machine("ssh", nested.clone());
        ide.show_lead(None).unwrap();
        ide.set_projects_view(ProjectsView { expanded: vec!["workpc".to_owned()], ..ProjectsView::default() });
    });
    choose_on_row(&fixture, "workpc/buildbox", 2, cx);
    assert_eq!(nested.test_machine.get(), Some(true));
    fixture.ide.read().events().emit(Event::TestMachinesChanged);

    fixture.click("right-tab-Tests", cx);
    let choose = |ix: usize, cx: &mut TestAppContext| {
        fixture.click("tests-machine", cx);
        fixture.wait("popup-menu", false, cx);
        cx.update_window(fixture.window, |_, window, cx| window.within("popup-menu").click(ix, cx)).unwrap();
        cx.run_until_parked();
        workspace.read().test_machine()
    };
    assert_eq!(choose(1, cx).as_deref(), Some("workpc/buildbox"));
    assert_eq!(choose(0, cx), None);

    let (ide, asked) = (fixture.ide.clone(), workspace.clone());
    let on = TestsOn::TestMachine("workpc/buildbox".into());
    runtime::spawn(async move { drop(start(&ide, &asked, Some("echo"), Some(on), None).await) }).detach();
    fixture.until("the tests were asked for there", cx, |_, _| workspace.read().test_runs().len() == 1);
    assert_eq!(workspace.read().test_machine().as_deref(), Some("workpc/buildbox"), "they run where they ran last");
    nested.test_machine.set(Some(false));
    fixture.ide.read().events().emit(Event::TestMachinesChanged);
    fixture.until("the project's own machine runs them", cx, |_, _| workspace.read().test_machine().is_none());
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
    fixture.wait("all-tests", false, cx);
    run_row(&fixture, 0, cx);
    fixture.until("the group runs", cx, |_, _| commands() == ["echo all but only adds removes"]);
    // The list gives way to the run, until it is opened again; the group opens over its tests.
    fixture.click("all-tests", cx);
    fixture.click(("test-row", 0usize), cx);
    // A test that did not run has a tab too, which runs it.
    fixture.click(("test-row", 1usize), cx);
    fixture.click("run-test", cx);
    fixture.until("the test of the tab runs", cx, |_, _| commands().last().is_some_and(|command| command == "echo all but only adds"));
    run_row(&fixture, 2, cx);
    fixture.until("the test runs", cx, |_, _| commands().last().is_some_and(|command| command == "echo all but only removes"));
    fixture.click("run-tests", cx);
    fixture.until("all run", cx, |_, _| commands().last().is_some_and(|command| command == "echo all"));
    let run = workspace.read().test_runs().last().unwrap().id();
    let place = SharedString::from(format!("test-run-place-{run}"));
    let shows_place = cx.update_window(fixture.window, |_, window, _| window.within("test-run-shown").try_find(place).is_some()).unwrap();
    assert!(shows_place, "where it runs is under how it stands");

    assert!(!fixture.shows(("test-row", 0usize), cx), "only the run shows");
    for time in ["over the run", "while it is open"] {
        fixture.click("find-tests", cx);
        fixture.wait("find-tests", false, cx);
        assert!(fixture.shows(("test-row", 0usize), cx), "finding the tests opens the list {time}");
    }
}

#[gpui_kit::test]
fn a_command_is_added_changed_and_removed_in_the_list_beside_the_run_button(cx: &mut TestAppContext) {
    let fixture = Fixture::with_plugins(Plugins::new(vec![Box::new(ProgramPlugin)], vec![]), cx);
    let WorkspaceHandle::Local { workspace, .. } = fixture.ide.read().current().unwrap() else {
        panic!("the project is of this engine");
    };
    let commands = || workspace.read().added_test_commands();
    let type_in = |text: &str, key: &str, cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| {
            window.input(text, cx);
            window.press(key, cx);
        })
        .unwrap();
        cx.run_until_parked();
    };
    fixture.click("right-tab-Tests", cx);
    fixture.click("tests-commands", cx);
    fixture.click("add-tests-command", cx);
    type_in("given up", "escape", cx);
    assert!(fixture.shows("add-tests-command", cx), "Escape leaves the list open");
    fixture.click("add-tests-command", cx);
    type_in("echo some", "enter", cx);
    assert_eq!((commands().added, commands().chosen.as_deref()), (vec!["echo some".to_string()], Some("echo some")));
    cx.update_window(fixture.window, |_, window, _| assert_eq!(window.find(("tests-command", 1usize)).selected(), Some(true))).unwrap();

    fixture.click(("edit-tests-command", 1usize), cx);
    type_in(" more", "enter", cx);
    assert_eq!(commands().added, ["echo some more"]);
    // Choosing closes the list, and the button runs what was chosen.
    fixture.click(("tests-command", 1usize), cx);
    assert!(!fixture.shows("add-tests-command", cx));
    fixture.click("run-tests", cx);
    fixture.until("the command chosen runs", cx, |_, _| workspace.read().test_runs().last().is_some_and(|run| run.command() == "echo some more"));

    fixture.click("tests-commands", cx);
    fixture.click(("remove-tests-command", 1usize), cx);
    assert!(commands().is_empty());
    assert!(!fixture.shows(("tests-command", 1usize), cx));
}
