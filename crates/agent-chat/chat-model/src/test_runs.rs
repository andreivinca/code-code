//! What is said of a test run, the same in every interface.

use loft_protocol::{FailedTest, TestProgress, TestRun, TestRunState, ThreadTests};

use crate::items::human_duration;

/// What the machine a run is on is called when it is the one asked from.
pub const THIS_MACHINE: &str = "this machine";

/// Where the run goes on, for people.
pub fn place(run: &TestProgress) -> &str {
    run.place.as_deref().unwrap_or(THIS_MACHINE)
}

/// How the run stands, in one line: `Running · 212 of 840`, `Failed · 3 of 840 · 1m 20s`.
/// Not every tool says how many tests it is about to run: then `Running · 212`.
pub fn headline(run: &TestRun) -> String {
    let TestProgress { state, passed, failed, ignored, expected, .. } = run.progress;
    let ended = passed + failed + ignored;
    let count = match state {
        TestRunState::Running if expected > ended => Some(format!("{ended} of {expected}")),
        TestRunState::Running if ended > 0 => Some(ended.to_string()),
        TestRunState::Passed if ended > 0 => Some(format!("{ended} tests")),
        TestRunState::Failed if failed > 0 => Some(format!("{failed} of {ended}")),
        TestRunState::Failed => run.exit_code.map(|code| format!("exit code {code}")),
        _ => None,
    };
    let took = run.took_ms.filter(|_| state.has_ended()).map(|ms| human_duration(ms as i64));
    let parts = [Some(said(state).to_string()), count, took];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// The machine the run of `tests` that goes on is on, or the last one was; `None` when it is
/// the project's own.
pub fn other_machine(tests: &ThreadTests) -> Option<&str> {
    tests.under_way.first().or(tests.last.as_ref())?.place.as_deref()
}

/// How far the run of `tests` that goes on is, for the row of their thread: `212/840`, or
/// `212` when no more are known of, or its state while no test is counted; `None` when none
/// goes on.
pub fn short_progress(tests: &ThreadTests) -> Option<String> {
    let run = tests.under_way.first()?;
    let ended = run.passed + run.failed + run.ignored;
    Some(match run.state {
        TestRunState::Running if run.expected > ended => format!("{ended}/{}", run.expected),
        TestRunState::Running if ended > 0 => ended.to_string(),
        state => said(state).to_lowercase(),
    })
}

fn said(state: TestRunState) -> &'static str {
    match state {
        TestRunState::Queued => "Queued",
        TestRunState::Running => "Running",
        TestRunState::Passed => "Passed",
        TestRunState::Failed => "Failed",
        TestRunState::Stopped => "Stopped",
        TestRunState::Interrupted => "Interrupted",
        TestRunState::NotStarted => "Could not start",
    }
}

/// The name of a failed test, with what it ran with.
pub fn full_name(test: &FailedTest) -> String {
    match test.group.is_empty() {
        true => test.name.clone(),
        false => format!("{} › {}", test.group, test.name),
    }
}

#[cfg(test)]
mod tests {
    use loft_protocol::{TestProgress, TestRun, TestRunState};

    use loft_protocol::ThreadTests;

    use super::{headline, other_machine, short_progress};

    #[test]
    fn a_threads_row_says_how_far_its_first_run_is() {
        let run = |id: &str, state, passed| TestProgress { run_id: id.into(), place: None, state, passed, failed: 1, ignored: 1, expected: 40 };
        let mut tests = ThreadTests::default();
        assert_eq!(short_progress(&tests), None);
        tests.note(run("1", TestRunState::Queued, 0));
        assert_eq!(short_progress(&tests).as_deref(), Some("queued"));
        tests.note(run("1", TestRunState::Running, 10));
        tests.note(run("2", TestRunState::Queued, 0));
        assert_eq!(short_progress(&tests).as_deref(), Some("12/40"));
        tests.note(run("1", TestRunState::Running, 38));
        assert_eq!(short_progress(&tests).as_deref(), Some("40"), "no more are known of");
        assert_eq!(other_machine(&tests), None);
        tests.note(TestProgress { place: Some("testbox".into()), ..run("1", TestRunState::Running, 11) });
        assert_eq!(other_machine(&tests), Some("testbox"));
    }

    #[test]
    fn a_headline_says_how_the_run_stands() {
        let run = |state, passed, failed, exit_code, took_ms| TestRun {
            progress: TestProgress { run_id: "1".into(), place: None, state, passed, failed, ignored: 0, expected: 40 },
            command: "cargo test".into(),
            exit_code,
            took_ms,
            failures: Vec::new(),
            reason: None,
        };
        assert_eq!(headline(&run(TestRunState::Queued, 0, 0, None, None)), "Queued");
        assert_eq!(headline(&run(TestRunState::Running, 11, 1, None, Some(5000))), "Running · 12 of 40");
        assert_eq!(headline(&run(TestRunState::Running, 39, 1, None, None)), "Running · 40");
        assert_eq!(headline(&run(TestRunState::Passed, 40, 0, Some(0), None)), "Passed · 40 tests");
        assert_eq!(headline(&run(TestRunState::Failed, 37, 3, Some(101), None)), "Failed · 3 of 40");
        assert_eq!(headline(&run(TestRunState::Failed, 0, 0, Some(101), None)), "Failed · exit code 101");
    }
}
