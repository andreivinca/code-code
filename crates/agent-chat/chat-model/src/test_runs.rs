//! What is said of a test run, the same in every interface.

use loft_protocol::{FailedTest, TestProgress, TestRun, TestRunState};

use crate::items::human_duration;

/// Where the run goes on, for people.
pub fn place(run: &TestProgress) -> &str {
    run.place.as_deref().unwrap_or("this machine")
}

/// How the run stands, in one line: `Running · 212 of 840`, `Failed · 3 of 840 · 1m 20s`.
pub fn headline(run: &TestRun) -> String {
    let TestProgress { state, passed, failed, ignored, expected, .. } = run.progress;
    let ended = passed + failed + ignored;
    let count = match state {
        TestRunState::Running if expected > 0 => Some(format!("{ended} of {expected}")),
        TestRunState::Passed if ended > 0 => Some(format!("{ended} tests")),
        TestRunState::Failed if failed > 0 => Some(format!("{failed} of {ended}")),
        TestRunState::Failed => run.exit_code.map(|code| format!("exit code {code}")),
        _ => None,
    };
    let took = run.took_ms.filter(|_| state.has_ended()).map(|ms| human_duration(ms as i64));
    let parts = [Some(said(state).to_string()), count, took];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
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

    use super::headline;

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
        assert_eq!(headline(&run(TestRunState::Passed, 40, 0, Some(0), None)), "Passed · 40 tests");
        assert_eq!(headline(&run(TestRunState::Failed, 37, 3, Some(101), None)), "Failed · 3 of 40");
        assert_eq!(headline(&run(TestRunState::Failed, 0, 0, Some(101), None)), "Failed · exit code 101");
    }
}
