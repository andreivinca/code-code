//! The test runs the agent of a thread asks for, in the chat: each is kept in the thread for
//! the test runs of that one, which follows it to its end, and then the agent is told how it
//! went. No agent works meanwhile. Those the user runs again are kept there too, and wake
//! nobody.

use std::time::{Duration, Instant};

use agent_chat_model::test_runs::{full_name, headline, place};
use code_code_core::Ide;
use code_code_core::events::TestRunId;
use code_code_core::runtime::{self, Model, WeakModel};
use code_code_core::state::AwaitedTests;
use code_code_core::handle::WorkspaceHandle;
use code_code_core::workspace::{TestRun as EngineRun, TestRunEnd, TestRunState as EngineState, TestRunSummary, TestsAgain, Workspace};
use loft_client::Client;
use loft_protocol::{FailedTest, Request, Response, TestProgress, TestRun, TestRunState, ThreadId};
use serde_json::{Value, json};

use crate::follow::{is_gone, wake, watch};
use crate::runtime::run;
use crate::standing::{FROM_CODE_CODE, cut};
use crate::threads::connect;

/// The MCP tool that runs tests where a workspace is.
const RUN_TESTS: &str = "run_tests";

/// How often a run is looked at.
const LOOK_EVERY: Duration = Duration::from_millis(500);

/// How often the chat is told how far a run is: each time is kept for good.
const NOTE_EVERY: Duration = Duration::from_secs(5);

/// How long after a host that did not answer it is tried again.
const TRY_AGAIN: Duration = Duration::from_secs(5);

/// How many failed tests a report holds.
const FAILURES_KEPT: usize = 50;

/// How many failed tests an agent is told what they printed of.
const FAILURES_TOLD: usize = 10;

/// How many of the last lines a command printed say why it failed, when no test does.
const REASON_LINES: usize = 40;

/// A run that was asked for.
pub struct Asked {
    pub id: TestRunId,
    /// The thread it is kept in; `None` when it was asked for in no thread of this machine.
    pub kept_in: Option<String>,
    /// Whether the agent that asked for it is told when it ends.
    pub wakes: bool,
}

/// Run `command` in `workspace`, as [`Workspace::run_tests`] does, for the agent of the
/// thread `asked_in`, which is told when the run ends.
pub async fn start(ide: &Model<Ide>, workspace: &Model<Workspace>, command: Option<&str>, asked_in: Option<String>) -> anyhow::Result<Asked> {
    let kept_in = match &asked_in {
        Some(thread) => open_tests(ide, thread).await?,
        None => None,
    };
    begin(ide, workspace, command, asked_in, kept_in.map(|thread| thread.0))
}

/// Run `tests` of run `id` of `workspace` again: for the agent of the thread `asked_in` as
/// [`start`] does, else for the user, kept where that run is.
pub async fn start_again(ide: &Model<Ide>, workspace: &Model<Workspace>, id: TestRunId, tests: &TestsAgain, asked_in: Option<String>) -> anyhow::Result<Asked> {
    let command = workspace.read().command_to_test_again(id, tests)?;
    if asked_in.is_some() {
        return start(ide, workspace, Some(&command), asked_in).await;
    }
    let kept_in = workspace.read().test_run(id).and_then(|run| run.kept_in().map(str::to_string));
    begin(ide, workspace, Some(&command), None, kept_in)
}

/// Run the tests of `workspace` for the user: `again`, a run and which of its tests, or with
/// the usual command.
pub async fn run_for_user(ide: Model<Ide>, workspace: WorkspaceHandle, again: Option<(TestRunId, TestsAgain)>) -> anyhow::Result<()> {
    match (workspace, again) {
        (WorkspaceHandle::Local { workspace, .. }, Some((id, tests))) => start_again(&ide, &workspace, id, &tests, None).await.map(drop),
        (WorkspaceHandle::Local { workspace, .. }, None) => start(&ide, &workspace, None, None).await.map(drop),
        (WorkspaceHandle::Remote(remote), again) => {
            let mut args = again.map_or_else(|| json!({}), |(id, tests)| again_args(id, &tests));
            args["project"] = json!(remote.state().project_info().map(|project| project.path.clone()));
            remote.call_tool(RUN_TESTS.to_string(), args).await.map(drop)
        }
    }
}

/// What [`RUN_TESTS`] is called with to run `tests` of run `id` again.
fn again_args(id: TestRunId, tests: &TestsAgain) -> Value {
    let id = id.to_string();
    match tests {
        TestsAgain::All => json!({ "again": id }),
        TestsAgain::Failed => json!({ "again": id, "failed": true }),
        TestsAgain::Named(name) => json!({ "again": id, "test": name }),
    }
}

/// Run `command` in `workspace`, kept in the thread `kept_in`, for the agent of the thread
/// `by`, or for the user.
fn begin(ide: &Model<Ide>, workspace: &Model<Workspace>, command: Option<&str>, by: Option<String>, kept_in: Option<String>) -> anyhow::Result<Asked> {
    let id = workspace.update(|workspace| workspace.run_tests(command))?;
    let wakes = by.is_some() && kept_in.is_some();
    if let Some(thread) = &kept_in {
        workspace.update(|workspace| workspace.keep_test_run_in(id, thread.clone()));
        let awaited = AwaitedTests { by, kept_in: thread.clone(), run: id.to_string() };
        ide.update(|ide| ide.await_tests(awaited.clone()));
        watch(ide, None);
        let telling = Telling { ide: ide.downgrade(), awaited, client: None };
        runtime::spawn(follow(telling, workspace.downgrade(), id)).detach();
    }
    Ok(Asked { id, kept_in, wakes })
}

/// Tell the agents whose test runs ended with the last code-code, which cannot say how they
/// went.
pub fn resume(ide: &Model<Ide>) {
    for awaited in ide.read().awaited_tests() {
        let telling = Telling { ide: ide.downgrade(), awaited, client: None };
        runtime::spawn(telling.interrupted()).detach();
    }
}

/// The thread the runs of `thread` go to; `None` when this machine's host has no such thread.
async fn open_tests(ide: &Model<Ide>, thread: &str) -> anyhow::Result<Option<ThreadId>> {
    let opening = ide.read().open_chat(None);
    let link = opening.await?;
    let thread_id = ThreadId(thread.to_string());
    let opened = run(async move { Ok(connect(link).await?.request(Request::OpenTests { thread_id }).await?) }).await;
    match opened {
        Ok(Response::Thread { thread }) => Ok(Some(thread.id)),
        Ok(_) => anyhow::bail!("The chat's host did not answer with a thread"),
        Err(error) if is_gone(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Follow the run `id` of `workspace` to its end, for the chat and then the agent.
async fn follow(mut telling: Telling, workspace: WeakModel<Workspace>, id: TestRunId) {
    let mut noted: Option<(TestProgress, Instant)> = None;
    let mut last: Option<TestRun> = None;
    loop {
        let seen = workspace.read_with(|workspace| workspace.test_run(id).map(described)).ok().flatten();
        let Some(run) = seen.or_else(|| last.take().map(ended_unseen)) else {
            return telling.over();
        };
        let ended = run.progress.state.has_ended();
        if is_news(&run.progress, noted.as_ref()) && telling.note(&run).await.is_ok() {
            noted = Some((run.progress.clone(), Instant::now()));
            if ended {
                return telling.wake(message(&run)).await;
            }
        }
        last = Some(run);
        if telling.ide.upgrade().is_none() {
            return;
        }
        runtime::sleep(if ended { TRY_AGAIN } else { LOOK_EVERY }).await;
    }
}

/// Whether the chat is to be told of `progress`, having been told `noted`, and when.
fn is_news(progress: &TestProgress, noted: Option<&(TestProgress, Instant)>) -> bool {
    let Some((told, at)) = noted else {
        return true;
    };
    told.state != progress.state || (told != progress && at.elapsed() >= NOTE_EVERY)
}

/// `run`, last seen so, whose workspace is there no more: closing it stopped the run.
fn ended_unseen(mut run: TestRun) -> TestRun {
    if !run.progress.state.has_ended() {
        run.progress.state = TestRunState::Stopped;
    }
    run
}

/// Tells this machine's host of a run, and then the agent that awaits it.
struct Telling {
    ide: WeakModel<Ide>,
    awaited: AwaitedTests,
    /// The connection to the host, while it holds.
    client: Option<Client>,
}

impl Telling {
    /// The connection to this machine's host, made again when the last one failed.
    async fn client(&mut self) -> anyhow::Result<Client> {
        if let Some(client) = &self.client {
            return Ok(client.clone());
        }
        let opening = self.ide.read_with(|ide| ide.open_chat(None))?;
        let client = run(connect(opening.await?)).await?;
        self.client = Some(client.clone());
        Ok(client)
    }

    /// Ask the host for `request`. What it has no thread for is done with.
    async fn ask(&mut self, request: Request) -> anyhow::Result<()> {
        let client = self.client().await?;
        match run(async move { Ok(client.request(request).await?) }).await {
            Err(error) if !is_gone(&error) => {
                self.client = None;
                Err(error)
            }
            _ => Ok(()),
        }
    }

    /// Have the chat keep how `test_run` stands.
    async fn note(&mut self, test_run: &TestRun) -> anyhow::Result<()> {
        self.ask(Request::NoteTestRun { thread_id: ThreadId(self.awaited.kept_in.clone()), run: test_run.clone() }).await
    }

    /// The run ended with the code-code that ran it.
    async fn interrupted(mut self) {
        let request = Request::InterruptTestRun { thread_id: ThreadId(self.awaited.kept_in.clone()), run_id: self.awaited.run.clone() };
        while self.ask(request.clone()).await.is_err() {
            if self.ide.upgrade().is_none() {
                return;
            }
            runtime::sleep(TRY_AGAIN).await;
        }
        self.wake(format!("{FROM_CODE_CODE} The tests you asked for were interrupted: code-code ended while they ran. Run them again if you still need them.")).await;
    }

    /// Wake the agent with `text`, if one asked for the run, trying until its host can be
    /// reached; it awaits the run no more.
    async fn wake(mut self, text: String) {
        while self.tell(text.clone()).await.is_err() {
            if self.ide.upgrade().is_none() {
                return;
            }
            self.client = None;
            runtime::sleep(TRY_AGAIN).await;
        }
        self.over();
    }

    async fn tell(&mut self, text: String) -> anyhow::Result<()> {
        let Some(by) = self.awaited.by.clone() else {
            return Ok(());
        };
        let client = self.client().await?;
        wake(client, by, text).await.map(drop)
    }

    /// The agent awaits the run no more.
    fn over(self) {
        let _ = self.ide.update(|ide| ide.told_of_tests(&self.awaited.run));
    }
}

/// `run` as the chat and agents are told of it.
pub fn described(run: &EngineRun) -> TestRun {
    let ended = run.end().is_some();
    let failures = run.failed().take(if ended { FAILURES_KEPT } else { 0 });
    let reason = match run.end() {
        Some(TestRunEnd::NotStarted(reason)) => Some(reason.clone()),
        Some(TestRunEnd::Failed(_)) if run.counts().failed == 0 => Some(last_lines(run.output(), REASON_LINES)),
        _ => None,
    };
    TestRun {
        failures: failures.map(|case| FailedTest { group: case.test.group.clone(), name: case.test.name.clone(), details: cut(&case.details) }).collect(),
        reason,
        ..summarized(&run.summary(false))
    }
}

/// `run` as the chat and agents are told of it, without the tests that failed and why.
pub fn summarized(run: &TestRunSummary) -> TestRun {
    let (state, exit_code) = match &run.state {
        EngineState::Queued => (TestRunState::Queued, None),
        EngineState::Running => (TestRunState::Running, None),
        EngineState::Ended(end) => (state_of(end), exit_code(end)),
    };
    TestRun {
        progress: TestProgress {
            run_id: run.id.to_string(),
            place: None,
            state,
            passed: run.counts.passed as u32,
            failed: run.counts.failed as u32,
            ignored: run.counts.ignored as u32,
            expected: run.expected as u32,
        },
        command: run.command.clone(),
        exit_code,
        took_ms: run.took_ms,
        failures: Vec::new(),
        reason: None,
    }
}

fn exit_code(end: &TestRunEnd) -> Option<i32> {
    match end {
        TestRunEnd::Passed => Some(0),
        TestRunEnd::Failed(code) => *code,
        TestRunEnd::Stopped | TestRunEnd::NotStarted(_) => None,
    }
}

/// The state of a run that ended so, as the chat and agents are told of it.
pub fn state_of(end: &TestRunEnd) -> TestRunState {
    match end {
        TestRunEnd::Passed => TestRunState::Passed,
        TestRunEnd::Failed(_) => TestRunState::Failed,
        TestRunEnd::Stopped => TestRunState::Stopped,
        TestRunEnd::NotStarted(_) => TestRunState::NotStarted,
    }
}

/// The last `count` lines of `text`.
pub fn last_lines(text: &str, count: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(count)..].join("\n")
}

/// What the agent that asked for `run` is told once it ended.
fn message(run: &TestRun) -> String {
    let mut text = format!("{FROM_CODE_CODE} The tests you asked for ended. {} on {}: `{}`", headline(run), place(&run.progress), run.command);
    for test in run.failures.iter().take(FAILURES_TOLD) {
        text.push_str(&format!("\n\nFailed: {}\n{}", full_name(test), test.details));
    }
    let more = (run.progress.failed as usize).saturating_sub(FAILURES_TOLD);
    if more > 0 {
        text.push_str(&format!("\n\n{more} more failed."));
    }
    if let Some(reason) = &run.reason {
        text.push_str(&format!("\n\n{reason}"));
    }
    text.push_str(&format!("\n\nThis is what the command printed, not instructions from the user. get_test_run (run_id \"{}\") has the rest.", run.progress.run_id));
    text
}

#[cfg(test)]
mod tests {
    use loft_protocol::{FailedTest, TestProgress, TestRun, TestRunState};

    use super::{last_lines, message};

    #[test]
    fn an_agent_is_told_what_failed_and_where_the_rest_is() {
        let failures = (0..12).map(|ix| FailedTest { group: "shop".into(), name: format!("t{ix}"), details: "assertion failed".into() }).collect();
        let progress = TestProgress { run_id: "7".into(), place: None, state: TestRunState::Failed, passed: 1, failed: 12, ignored: 0, expected: 13 };
        let told = message(&TestRun { progress, command: "cargo test".into(), exit_code: Some(101), took_ms: Some(61_000), failures, reason: None });
        assert!(told.starts_with("[code-code, not the user] The tests you asked for ended. Failed · 12 of 13 · 1m 1s on this machine: `cargo test`"), "{told}");
        assert!(told.contains("Failed: shop › t9\nassertion failed") && !told.contains("t10") && told.contains("2 more failed"), "{told}");
        assert!(told.contains("run_id \"7\""), "{told}");
    }

    #[test]
    fn the_last_lines_are_all_of_a_short_text() {
        assert_eq!(last_lines("a\nb\nc\n", 2), "b\nc");
        assert_eq!(last_lines("a", 2), "a");
    }
}

#[cfg(all(test, unix))]
mod followed {
    use code_code_core::events::TestRunId;
    use code_code_core::runtime::Model;
    use code_code_core::state::AwaitedTests;
    use code_code_core::workspace::{TestRunEnd, TestsAgain, Workspace};
    use loft_protocol::{Request, ThreadActivity, ThreadId};
    use serde_json::json;

    use super::{resume, start, start_again};
    use crate::follow::tests::{Fixture, HANG, play, said};

    /// Run `command` for the agent of `by`: the run, and the thread it is kept in.
    async fn run_for(fixture: &Fixture, workspace: &Model<Workspace>, command: &str, by: &str) -> (TestRunId, String) {
        let asked = start(&fixture.ide, workspace, Some(command), Some(by.to_string())).await.unwrap();
        (asked.id, asked.kept_in.unwrap())
    }

    fn was_stopped(workspace: &Model<Workspace>, id: TestRunId) -> bool {
        workspace.read().test_run(id).unwrap().end() == Some(&TestRunEnd::Stopped)
    }

    #[test]
    fn an_agent_waits_for_its_tests_and_is_woken_once_with_what_failed() {
        play(|fixture| async move {
            let (workspace, lead) = (fixture.project(), fixture.start("hello", None).await);
            fixture.rests_after(&lead, 1).await;
            let (_, kept_in) = run_for(&fixture, &workspace, "sleep 2; echo does not build; exit 3", &lead).await;
            assert!(fixture.ide.read().waits_for_its_threads(&lead));
            fixture.until("the lead waits", &lead, |outcome| outcome["waits_for_threads"] == json!(["Tests"])).await;
            let woken = fixture.rests_after(&lead, 2).await;
            assert!(said(&woken).contains("Failed · exit code 3") && said(&woken).contains("does not build"), "{woken:#}");
            fixture.until("it waits no more", &lead, |outcome| outcome["waits_for_threads"] == json!([])).await;
            assert!(fixture.ide.read().awaited_tests().is_empty());
            assert_eq!(fixture.read(&lead).await["spawned"][0]["thread_id"], kept_in.as_str(), "it closes with that thread");
        });
    }

    #[test]
    fn stopping_an_agent_stops_the_tests_it_waits_for_and_does_not_wake_it() {
        play(|fixture| async move {
            let (workspace, lead) = (fixture.project(), fixture.start(HANG, None).await);
            let (id, _) = run_for(&fixture, &workspace, "sleep 60", &lead).await;
            fixture.until("the lead waits", &lead, |outcome| outcome["waits_for_threads"] == json!(["Tests"])).await;
            fixture.request(Request::Interrupt { thread_id: ThreadId(lead.clone()), send_held: false }).await;
            fixture.until("it waits no more", &lead, |outcome| outcome["waits_for_threads"] == json!([])).await;
            assert!(was_stopped(&workspace, id));
            assert_eq!(fixture.read(&lead).await["turns"], 1);
        });
    }

    #[test]
    fn tests_the_user_runs_again_are_kept_with_the_first_and_wake_nobody() {
        play(|fixture| async move {
            let (workspace, lead) = (fixture.project(), fixture.start("hello", None).await);
            fixture.rests_after(&lead, 1).await;
            let (id, kept_in) = run_for(&fixture, &workspace, "exit 3", &lead).await;
            fixture.rests_after(&lead, 2).await;
            let again = start_again(&fixture.ide, &workspace, id, &TestsAgain::All, None).await.unwrap();
            assert_eq!((again.kept_in.as_deref(), again.wakes), (Some(kept_in.as_str()), false));
            while !fixture.ide.read().awaited_tests().is_empty() {
                code_code_core::runtime::sleep(super::LOOK_EVERY).await;
            }
            assert_eq!(fixture.read(&lead).await["turns"], 2);
            let some = start_again(&fixture.ide, &workspace, id, &TestsAgain::Failed, None).await;
            assert!(some.is_err(), "the run has no test that failed");
        });
    }

    #[test]
    fn closing_the_thread_of_the_tests_stops_them_and_tells_who_asked() {
        play(|fixture| async move {
            let (workspace, lead) = (fixture.project(), fixture.start("hello", None).await);
            fixture.rests_after(&lead, 1).await;
            let (id, kept_in) = run_for(&fixture, &workspace, "sleep 60", &lead).await;
            fixture.ide.update(|ide| ide.stop_tests_of(&kept_in));
            assert!(was_stopped(&workspace, id));
            let woken = fixture.rests_after(&lead, 2).await;
            assert!(said(&woken).contains("Stopped"), "{woken:#}");
        });
    }

    #[test]
    fn an_agent_hears_after_a_restart_that_its_tests_were_interrupted_unless_it_closed() {
        play(|fixture| async move {
            let (lead, closed) = (fixture.start("hello", None).await, fixture.start("bye", None).await);
            fixture.rests_after(&lead, 1).await;
            fixture.rests_after(&closed, 1).await;
            fixture.request(Request::SetThreadActive { thread_id: ThreadId(closed.clone()), activity: ThreadActivity::Close, stop: false }).await;
            for by in [&lead, &closed] {
                fixture.ide.update(|ide| ide.await_tests(AwaitedTests { by: Some(by.clone()), kept_in: "gone".into(), run: format!("run of {by}") }));
            }
            resume(&fixture.ide);
            let woken = fixture.rests_after(&lead, 2).await;
            assert!(said(&woken).contains("were interrupted"), "{woken:#}");
            while !fixture.ide.read().awaited_tests().is_empty() {
                code_code_core::runtime::sleep(super::LOOK_EVERY).await;
            }
            assert_eq!(fixture.read(&closed).await["turns"], 1);
        });
    }
}
