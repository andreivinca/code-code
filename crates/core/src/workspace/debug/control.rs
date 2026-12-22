//! Debugging as callers drive it and read it: what the debugger is doing, the
//! values of a frame of the paused app, and pausing, stepping and continuing.

use std::future::Future;
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::watches::{WatchValue, evaluate_watches};
use crate::debugger::{self, DapClient, Inspected, StackFrame, Thread};
use crate::runtime;
use crate::workspace::{RunState, Workspace};

/// How to step from the statement the program is paused at.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum Step {
    Over,
    Into,
    Out,
}

impl Step {
    fn command(self) -> &'static str {
        match self {
            Step::Over => "next",
            Step::Into => "stepIn",
            Step::Out => "stepOut",
        }
    }
}

/// An app under the debugger, as callers see it.
pub struct DebugApp {
    pub name: String,
    pub paused: bool,
}

/// The app the debugger stopped, why, and its call stack.
pub struct PausedApp {
    pub app: String,
    pub reason: String,
    pub thread: i64,
    pub frames: Vec<StackFrame>,
}

/// The variables of a frame of the paused app, and the watches' values there.
pub struct FrameValues {
    pub locals: Vec<Inspected>,
    pub watches: Vec<WatchValue>,
}

/// What the debugger is doing in a workspace, in a word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebugState {
    Paused,
    Running,
    Starting,
    NotDebugging,
}

impl DebugState {
    pub fn as_str(self) -> &'static str {
        match self {
            DebugState::Paused => "paused",
            DebugState::Running => "running",
            DebugState::Starting => "starting",
            DebugState::NotDebugging => "not debugging",
        }
    }
}

/// What the debugger is doing in a workspace.
pub struct DebugStatus {
    /// `paused`, `running`, `starting` or `not debugging`.
    pub state: DebugState,
    pub apps: Vec<DebugApp>,
    pub paused: Option<PausedApp>,
}

/// A frame of the paused app, and what reads its values.
pub(in crate::workspace) struct PausedFrame {
    /// The debugger of the paused app.
    pub(in crate::workspace) client: Rc<DapClient>,
    /// The frame's id, valid only while the app stays paused where it is.
    pub(in crate::workspace) frame_id: i64,
    /// The scopes whose variables the app's plugin leaves out.
    pub(in crate::workspace) skipped_scopes: Vec<String>,
}

/// Debugging as callers drive it: the toolbar, the keys and agents.
impl Workspace {
    /// Whether there is nothing to wait for: the app paused and its call stack has
    /// arrived, or nothing runs (or is about to) under the debugger.
    pub fn debug_settled(&self) -> bool {
        match self.debug.paused() {
            Some(target) => target.stopped.as_ref().is_some_and(|pause| pause.frames.is_some()),
            None => !self.debug.is_active() && !self.debug_build_running(),
        }
    }

    /// A build F5 started is under way; the apps start under the debugger after it.
    fn debug_build_running(&self) -> bool {
        self.run.state == RunState::Building && self.run.debug
    }

    /// The apps under the debugger and, when one is paused, why and its call stack.
    pub fn debug_status(&self) -> DebugStatus {
        let apps = self.debug.targets.iter().map(|t| DebugApp { name: t.name.clone(), paused: t.stopped.is_some() }).collect();
        let state = if self.debug.is_paused() {
            DebugState::Paused
        } else if !self.debug.targets.is_empty() {
            DebugState::Running
        } else if self.debug.is_active() || self.debug_build_running() {
            DebugState::Starting
        } else {
            DebugState::NotDebugging
        };
        let paused = self.debug.paused().and_then(|target| {
            let pause = target.stopped.as_ref()?;
            Some(PausedApp { app: target.name.clone(), reason: pause.reason.clone(), thread: pause.thread, frames: pause.frames.clone().unwrap_or_default() })
        });
        DebugStatus { state, apps, paused }
    }

    /// The debugger of the paused app and the id of its frame `frame`; `None` when
    /// nothing is paused or the call stack is empty (or still on its way).
    pub(in crate::workspace) fn paused_frame(&self, frame: usize) -> anyhow::Result<Option<PausedFrame>> {
        let Some(target) = self.debug.paused() else {
            return Ok(None);
        };
        if target.frames().is_empty() {
            return Ok(None);
        }
        Ok(Some(PausedFrame { client: target.client.clone(), frame_id: target.frame_id(frame)?, skipped_scopes: target.adapter.skipped_scopes.clone() }))
    }

    /// The variables of frame `frame` of the paused app and the watches' values there
    /// (`depth` levels of members); `None` when nothing is paused or the call stack is empty.
    pub fn frame_values(&self, frame: usize, depth: usize) -> anyhow::Result<impl Future<Output = anyhow::Result<Option<FrameValues>>> + use<>> {
        let at = self.paused_frame(frame)?;
        let watches = self.watches.clone();
        Ok(async move {
            let Some(PausedFrame { client, frame_id, skipped_scopes }) = at else {
                return Ok(None);
            };
            let variables = debugger::frame_variables(&client, frame_id, &skipped_scopes).await?;
            let locals = debugger::inspect_variables(&client, variables, depth).await;
            let watches = evaluate_watches(&client, frame_id, &watches, depth).await;
            Ok(Some(FrameValues { locals, watches }))
        })
    }

    /// Go on from where the app paused: to the next breakpoint, or one step.
    pub fn continue_debugging(&mut self, step: Option<Step>) -> anyhow::Result<()> {
        anyhow::ensure!(self.debug.is_paused(), "Not paused; see get_debug_state");
        match step {
            Some(step) => self.resume(step.command()),
            None => self.resume("continue"),
        }
        Ok(())
    }

    /// Break All: pause every app that runs.
    pub fn pause_debugging(&mut self) -> anyhow::Result<()> {
        anyhow::ensure!(self.debug.targets.iter().any(|t| t.stopped.is_none()), "Nothing runs under the debugger");
        for target in self.debug.targets.iter().filter(|t| t.stopped.is_none()) {
            let client = target.client.clone();
            runtime::spawn(async move {
                let body = client.request("threads", json!({})).await?;
                let threads: Vec<Thread> = serde_json::from_value(body["threads"].clone())?;
                if let Some(thread) = threads.first() {
                    client.request("pause", json!({ "threadId": thread.id })).await?;
                }
                anyhow::Ok(())
            })
            .detach();
        }
        Ok(())
    }

    /// Evaluate `expression` in frame `frame` of the paused app.
    pub fn evaluate(&self, expression: &str, frame: usize, depth: usize) -> anyhow::Result<impl Future<Output = anyhow::Result<Inspected>> + use<>> {
        let target = self.debug.paused().ok_or_else(|| anyhow::anyhow!("Not paused; see get_debug_state"))?;
        let frame_id = target.frame_id(frame)?;
        let (client, expression) = (target.client.clone(), expression.to_string());
        Ok(async move { debugger::evaluate(&client, frame_id, &expression, depth).await })
    }
}
