//! A project's tests, as the phone's Tests page and its screens ask for them, and what runs them.

use anyhow::Result;
use code_code_chat::test_runs::{PROJECT_TESTS, TestsPage, TestsQuestion, ToolCall};
use code_code_core::events::TestRunId;
use code_code_core::plugin::{TestGroup, TestName};
use code_code_core::workspace::{TestOutputPart, TestReport, TestRow};
use code_code_remote_client::Session;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::{Target, call, run};

/// What is known of the tests of `target`, without the tests themselves.
pub async fn page(session: Session, target: Target) -> Result<TestsPage> {
    ask(&session, &target, TestsQuestion::Page).await
}

/// The tests of run `id` that ended, from the one numbered `from` on.
pub async fn ended(session: Session, target: Target, id: TestRunId, from: usize) -> Result<Vec<TestRow>> {
    ask(&session, &target, TestsQuestion::Tests { id, from }).await
}

/// The tests the last search found.
pub async fn found(session: Session, target: Target) -> Result<Vec<TestGroup>> {
    ask(&session, &target, TestsQuestion::Found).await
}

/// How `test` ended in run `id`, or last when `None`.
pub async fn report(session: Session, target: Target, id: Option<TestRunId>, test: TestName) -> Result<TestReport> {
    ask(&session, &target, TestsQuestion::Report { id, test }).await
}

/// What run or search `id` printed, from the byte numbered `from` on, as much as goes at once.
pub async fn output(session: Session, target: Target, id: TestRunId, from: usize) -> Result<TestOutputPart> {
    ask(&session, &target, TestsQuestion::Output { id, from }).await
}

/// Find the tests of `target`, without waiting until they are.
pub async fn find(session: Session, target: Target) -> Result<()> {
    change(session, target, ("find_tests", json!({ "refresh": true, "wait": false }))).await
}

pub async fn stop_finding(session: Session, target: Target) -> Result<()> {
    ask::<Value>(&session, &target, TestsQuestion::StopFinding).await.map(drop)
}

/// Stop the run `id` of `target`.
pub async fn stop(session: Session, target: Target, id: TestRunId) -> Result<()> {
    change(session, target, ("stop_test_run", json!({ "run_id": id.to_string() }))).await
}

/// Make `call`, which changes something of the tests of `target`.
pub async fn change(session: Session, target: Target, (tool, mut args): ToolCall) -> Result<()> {
    args["project"] = json!(target.project.path);
    run(&session, &target, tool, args).await.map(drop)
}

async fn ask<T: DeserializeOwned>(session: &Session, target: &Target, question: TestsQuestion) -> Result<T> {
    call(session, target, PROJECT_TESTS, json!({ "project": target.project.path, "question": question })).await
}
