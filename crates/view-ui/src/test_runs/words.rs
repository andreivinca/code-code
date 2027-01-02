//! What is said of a project's tests, of a run and of one test.

use agent_chat_model::reports::local_time_ms;
use code_code_chat::test_runs::ProjectTests;
use code_code_core::machine_name::own_name;
use code_code_core::plugin::{TestOutcome, TestSearchNeeds};
use code_code_core::workspace::{FoundSummary, TestReport, TestRunEnd, TestRunState, TestRunSummary, TestSearchStatus};
use gpui_kit::assets::IconName;

/// What `machine`, a test machine by its name from the project's (the project's own for `None`),
/// is called, and its icon. `host` is the name of the project's own, `None` when the user sits at
/// it; `machines` are the names and the labels of those the tests can run on.
pub fn place(machine: Option<&str>, host: Option<&str>, machines: &[(String, String)]) -> (IconName, String) {
    let Some(name) = machine else {
        return (IconName::Monitor, host.map_or("Local", own_name).to_string());
    };
    let label = machines.iter().find(|(machine, _)| machine == name).map_or_else(|| own_name(name), |(_, label)| label);
    (IconName::FlaskConical, label.to_string())
}

/// What [`place`] says, where the user chooses among the machines: which one the project is on
/// too.
pub fn place_to_choose(machine: Option<&str>, host: Option<&str>, machines: &[(String, String)]) -> (IconName, String) {
    let (icon, name) = place(machine, host, machines);
    match (machine, host) {
        (None, None) => (icon, "Project host (local)".to_string()),
        (None, Some(_)) => (icon, format!("Project host ({name})")),
        (Some(_), _) => (icon, name),
    }
}

/// What the button says that deletes the copy of the project that a test machine called `place`
/// keeps.
pub fn free_up_label(place: &str) -> String {
    format!("Free Up {place}: Delete Its Copy of the Project")
}

/// What the button says that runs the tests of the command chosen: how many, when all were
/// found and no other command was chosen.
pub fn run_label(tests: &ProjectTests) -> String {
    let found = tests.found().filter(|found| !found.lacks_tests && tests.added.chosen.is_none());
    let count = found.map(|found| found.tests).filter(|count| *count > 0);
    match count {
        Some(1) => "Run 1 Test".to_string(),
        Some(count) => format!("Run {count} Tests"),
        None => "Run Tests".to_string(),
    }
}

/// What the button says that finds the tests.
pub fn find_label(needs: TestSearchNeeds) -> &'static str {
    match needs {
        TestSearchNeeds::Nothing => "Find Tests",
        TestSearchNeeds::Build => "Build and Find Tests",
        TestSearchNeeds::Install => "Install and Find Tests",
    }
}

/// What a search for the tests does.
pub fn finding(needs: TestSearchNeeds) -> &'static str {
    match needs {
        TestSearchNeeds::Nothing => "Finding the tests…",
        TestSearchNeeds::Build => "Building to find the tests…",
        TestSearchNeeds::Install => "Installing to find the tests…",
    }
}

/// That `search` did not find all the tests.
pub fn search_failed(search: &TestSearchStatus) -> &'static str {
    match search.found {
        Some(_) => "Not all tests were found",
        None => "The tests were not found",
    }
}

/// How many tests were `found`, and when.
pub fn counted(found: &FoundSummary) -> String {
    let counted = match (found.tests, found.groups) {
        (0, 0) => "No tests were found".to_string(),
        (0, 1) => "1 test file, whose tests show as they run".to_string(),
        (0, files) => format!("{files} test files, whose tests show as they run"),
        (tests, _) if found.lacks_tests => format!("{tests} tests, and files whose tests show as they run"),
        (1, _) => "1 test".to_string(),
        (tests, _) => format!("{tests} tests"),
    };
    let time = local_time_ms(found.at_ms).map(|time| format!(" · found at {time}"));
    format!("{counted}{}", time.unwrap_or_default())
}

/// What stands in place of the tests before any is known; `None` while `search` itself says how
/// it goes.
pub fn nothing_known(search: Option<&TestSearchStatus>) -> Option<&'static str> {
    let Some(search) = search else {
        return Some("The tests show here as they run.");
    };
    if search.stage.is_some() || search.failure.is_some() {
        return None;
    }
    Some(match search.needs {
        TestSearchNeeds::Nothing => "The tests are not known yet.",
        TestSearchNeeds::Build => "The tests are not known yet. Finding them builds the project, without running any.",
        TestSearchNeeds::Install => "The tests are not known yet. Finding them installs the project's dependencies first, without running any.",
    })
}

/// What stands in place of the tests of `run` while there are none.
pub fn without_tests(run: &TestRunSummary) -> String {
    match &run.state {
        TestRunState::Sending { .. } => "The project's files go to the test machine first.".into(),
        TestRunState::Queued => "The tests show here once the run starts.".into(),
        TestRunState::Running => "The tests show here as they end. The command may build first.".into(),
        TestRunState::Ended(TestRunEnd::NotStarted(reason) | TestRunEnd::Interrupted(reason)) => reason.clone(),
        TestRunState::Ended(TestRunEnd::Stopped) => "It was stopped before a test ended.".into(),
        TestRunState::Ended(_) => "code-code found no tests in what this command printed.".into(),
    }
}

/// Which tests the one of `report` is among, and how it ended.
pub fn about_test(report: &TestReport) -> String {
    let said = match report.ending.as_ref().map(|ending| ending.outcome) {
        None => "not run yet",
        Some(TestOutcome::Passed) => "passed",
        Some(TestOutcome::Failed) => "failed",
        Some(TestOutcome::Ignored) => "ignored",
    };
    match report.test.group.is_empty() {
        true => said.to_string(),
        false => format!("{} · {said}", report.test.group),
    }
}

/// What stands in place of what a test printed that ended so, or did not run.
pub fn without_details(outcome: Option<TestOutcome>) -> &'static str {
    match outcome {
        None => "How it ends shows here once it runs.",
        Some(TestOutcome::Passed) => "What a test that passes prints is not shown by the command.",
        Some(TestOutcome::Failed) => "The command did not say what it printed.",
        Some(TestOutcome::Ignored) => "The run left it out.",
    }
}

#[cfg(test)]
mod tests {
    use super::{place, place_to_choose};

    #[test]
    fn the_project_s_own_machine_is_told_from_the_test_machines() {
        let machines = [("buildbox".to_string(), "Bench".to_string())];
        let called = |machine: Option<&str>, host: Option<&str>| (place(machine, host, &machines).1, place_to_choose(machine, host, &machines).1);
        let both = |short: &str, long: &str| (short.to_string(), long.to_string());
        assert_eq!(called(None, None), both("Local", "Project host (local)"));
        assert_eq!(called(None, Some("workpc/boxdev")), both("boxdev", "Project host (boxdev)"));
        assert_eq!(called(Some("buildbox"), None), both("Bench", "Bench"));
        assert_eq!(called(Some("gone/oldbox"), None), both("oldbox", "oldbox"));
    }
}
