//! Debugging: the apps F5 starts under netcoredbg, what the debugger reports
//! about them, and pausing, stepping and continuing them.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::*;
use serde_json::{Value, json};

use super::debug_watches::evaluate_watches;
use super::{RunState, Workspace};
use crate::debugger::{self, DapClient, DapEvent, StackFrame, Stopped, Thread};
use crate::dotnet::{DebugLaunch, RunTarget};
use crate::panels::debug::DebugPanelEvent;
use crate::terminal::{Exit, TerminalKind, TerminalView};

/// One app under the debugger.
struct DebugTarget {
    id: usize,
    name: String,
    client: Rc<DapClient>,
    /// The tab that shows the app's output.
    output: Entity<TerminalView>,
    /// Set while the app is paused.
    stopped: Option<Pause>,
    exit_code: Option<i32>,
}

/// Where and why an app is paused.
struct Pause {
    thread: i64,
    /// Why it stopped, as the status bar says it.
    reason: String,
    /// The call stack, once the debugger has sent it.
    frames: Option<Vec<StackFrame>>,
}

/// The apps running under the debugger in a workspace.
#[derive(Default)]
pub(super) struct DebugSession {
    targets: Vec<DebugTarget>,
    /// Apps still waiting for the debugger (its download) or for MSBuild before they start.
    starting: usize,
    next_id: usize,
    /// The app that paused last: the one stepping and the Debug panel act on.
    focus: Option<usize>,
}

impl DebugSession {
    pub(super) fn is_active(&self) -> bool {
        !self.targets.is_empty() || self.starting > 0
    }

    pub(super) fn is_paused(&self) -> bool {
        self.paused().is_some()
    }

    fn paused(&self) -> Option<&DebugTarget> {
        self.focus.and_then(|id| self.target(id)).filter(|t| t.stopped.is_some())
    }

    fn target(&self, id: usize) -> Option<&DebugTarget> {
        self.targets.iter().find(|t| t.id == id)
    }

    fn target_mut(&mut self, id: usize) -> Option<&mut DebugTarget> {
        self.targets.iter_mut().find(|t| t.id == id)
    }
}

/// How to step from the statement the program is paused at.
#[derive(Clone, Copy)]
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

impl Workspace {
    /// Start `target` under the debugger once there is one (downloaded on first use)
    /// and MSBuild has said where its program is. Its output goes to a tab of its own.
    pub(super) fn start_debugging(&mut self, target: &RunTarget, cx: &mut Context<Self>) {
        let output = self.add_output_terminal(TerminalKind::Run(target.name.clone()), &target.name, cx);
        self.debug.starting += 1;
        if debugger::find_netcoredbg().is_none() {
            output.update(cx, |o, cx| o.feed("\x1b[90mDownloading the debugger (netcoredbg), only this once...\x1b[0m\n", cx));
        }
        let profile = self.launch_settings(target).cloned();
        let (name, configuration) = (target.name.clone(), self.configuration.clone());
        let target = target.clone();
        let prepare = cx.background_spawn(async move {
            let adapter = debugger::ensure_netcoredbg()?;
            let launch = DebugLaunch::resolve(&target, profile.as_ref(), &configuration)?;
            anyhow::Ok((adapter, launch))
        });
        cx.spawn(async move |this, cx| {
            let prepared = prepare.await;
            let _ = this.update(cx, |this, cx| this.launch_under_debugger(name, output, prepared, cx));
        })
        .detach();
    }

    fn launch_under_debugger(&mut self, name: String, output: Entity<TerminalView>, prepared: anyhow::Result<(PathBuf, DebugLaunch)>, cx: &mut Context<Self>) {
        self.debug.starting -= 1;
        // Stopped, or its tab closed, while the debugger downloaded or MSBuild answered.
        if !output.read(cx).is_running() {
            return;
        }
        let started = prepared.and_then(|(adapter, launch)| Ok((launch, DapClient::start(&adapter)?)));
        let (launch, (client, events)) = match started {
            Ok(started) => started,
            Err(error) => {
                self.show_debug_error(&output, &error, cx);
                output.update(cx, |o, cx| o.finish(Exit::Killed, cx));
                return;
            }
        };
        let client = Rc::new(client);
        let id = self.debug.next_id;
        self.debug.next_id += 1;
        self.debug.targets.push(DebugTarget { id, name, client: client.clone(), output, stopped: None, exit_code: None });

        // The events stop when the debugger exits (or is killed); the app is over then.
        cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                if this.update(cx, |this, cx| this.on_debug_event(id, event, cx)).is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| this.end_debug_target(id, cx));
        })
        .detach();

        cx.spawn(async move |this, cx| {
            let initialize = json!({
                "clientID": "code-code",
                "clientName": "code-code",
                "adapterID": "coreclr",
                "linesStartAt1": true,
                "columnsStartAt1": true,
                "pathFormat": "path",
            });
            let launched = async {
                client.request("initialize", initialize).await?;
                let arguments = json!({
                    "program": launch.program,
                    "args": launch.args,
                    "cwd": launch.cwd,
                    "env": launch.env,
                    "stopAtEntry": false,
                    "justMyCode": true,
                });
                client.request("launch", arguments).await
            };
            if let Err(error) = launched.await {
                let _ = this.update(cx, |this, cx| this.fail_debug_target(id, error, cx));
            }
        })
        .detach();
    }

    fn on_debug_event(&mut self, id: usize, event: DapEvent, cx: &mut Context<Self>) {
        match event.name.as_str() {
            "initialized" => self.configure_debug_target(id, cx),
            "output" => self.on_debug_output(id, &event.body, cx),
            "stopped" => {
                if let Ok(stopped) = serde_json::from_value::<Stopped>(event.body) {
                    self.on_stopped(id, stopped, cx);
                }
            }
            "continued" => {
                if let Some(target) = self.debug.target_mut(id) {
                    target.stopped = None;
                }
                if self.debug.focus == Some(id) {
                    self.clear_stop(cx);
                }
            }
            "exited" => {
                if let Some(target) = self.debug.target_mut(id) {
                    target.exit_code = event.body["exitCode"].as_i64().map(|code| code as i32);
                }
            }
            "terminated" => self.end_debug_target(id, cx),
            _ => {}
        }
    }

    /// The debugger is ready for the breakpoints; the app starts once it has them.
    fn configure_debug_target(&mut self, id: usize, cx: &mut Context<Self>) {
        let Some(client) = self.debug.target(id).map(|t| t.client.clone()) else { return };
        let breakpoints: Vec<_> = self.marks.borrow().breakpoints.files().map(|(path, rows)| set_breakpoints(&client, path, rows.iter().copied())).collect();
        // Like Visual Studio: stop where the app's own code leaves an exception unhandled.
        let exceptions = client.request("setExceptionBreakpoints", json!({ "filters": ["user-unhandled"] }));
        cx.spawn(async move |this, cx| {
            // A breakpoint in a file the app does not use is no reason to fail.
            for breakpoints in breakpoints {
                let _ = breakpoints.await;
            }
            let _ = exceptions.await;
            if let Err(error) = client.request("configurationDone", json!({})).await {
                let _ = this.update(cx, |this, cx| this.fail_debug_target(id, error, cx));
            }
        })
        .detach();
    }

    /// Tell every app under the debugger about `path`'s breakpoints now.
    pub(super) fn send_breakpoints(&self, path: &Path, cx: &mut Context<Self>) {
        let rows: Vec<usize> = self.marks.borrow().breakpoints.rows(path).map(|r| r.iter().copied().collect()).unwrap_or_default();
        for target in &self.debug.targets {
            let request = set_breakpoints(&target.client, path, rows.iter().copied());
            cx.background_spawn(async move {
                let _ = request.await;
            })
            .detach();
        }
    }

    fn on_debug_output(&mut self, id: usize, body: &Value, cx: &mut Context<Self>) {
        let Some(target) = self.debug.target(id) else { return };
        let text = body["output"].as_str().unwrap_or_default();
        let text = match body["category"].as_str().unwrap_or("console") {
            "stdout" | "stderr" => text.to_string(),
            "telemetry" => return,
            // The debugger's own messages, dimmed.
            _ => format!("\x1b[90m{text}\x1b[0m"),
        };
        target.output.update(cx, |o, cx| o.feed(&text, cx));
    }

    /// A thread hit a breakpoint, finished a step or threw: show where it is.
    fn on_stopped(&mut self, id: usize, stopped: Stopped, cx: &mut Context<Self>) {
        let Some(thread) = stopped.thread_id else { return };
        let Some(target) = self.debug.target_mut(id) else { return };
        target.stopped = Some(Pause { thread, reason: "Paused".into(), frames: None });
        let client = target.client.clone();
        self.debug.focus = Some(id);
        let stack = client.request("stackTrace", json!({ "threadId": thread, "startFrame": 0, "levels": 200 }));
        let exception = (stopped.reason == "exception").then(|| client.request("exceptionInfo", json!({ "threadId": thread })));
        cx.spawn(async move |this, cx| {
            let frames = match stack.await {
                Ok(body) => serde_json::from_value::<Vec<StackFrame>>(body["stackFrames"].clone()).unwrap_or_default(),
                Err(_) => Vec::new(),
            };
            let exception = match exception {
                Some(request) => request.await.ok(),
                None => None,
            };
            let status = match (&exception, stopped.reason.as_str()) {
                (Some(info), _) => format!("Exception: {}", info["description"].as_str().or(info["exceptionId"].as_str()).unwrap_or("unhandled")),
                (None, "breakpoint") => "Paused at a breakpoint".to_string(),
                (None, "exception") => format!("Exception: {}", stopped.text.as_deref().unwrap_or("unhandled")),
                (None, _) => "Paused".to_string(),
            };
            let _ = this.update(cx, |this, cx| {
                // It may have gone on (or ended) while the stack was on its way.
                if this.debug.focus != Some(id) {
                    return;
                }
                let Some(pause) = this.debug.target_mut(id).and_then(|t| t.stopped.as_mut()) else { return };
                pause.reason = status.clone();
                pause.frames = Some(frames.clone());
                this.status = status.into();
                this.debug_panel.update(cx, |panel, cx| panel.show_stop(client, frames, cx));
                this.show_debug_tab(cx);
            });
        })
        .detach();
    }

    pub(super) fn on_debug_panel_event(&mut self, event: &DebugPanelEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            DebugPanelEvent::ShowFrame(frame) => self.show_frame(frame, window, cx),
            DebugPanelEvent::AddWatch(expression) => {
                let _ = self.add_watch(expression, cx);
            }
            DebugPanelEvent::RemoveWatch(ix) => self.remove_watch_at(*ix, cx),
        }
    }

    /// The Debug panel chose a frame: show its statement.
    fn show_frame(&mut self, frame: &StackFrame, window: &mut Window, cx: &mut Context<Self>) {
        let location = frame.path().filter(|p| p.is_file()).map(|p| (p.clone(), frame.line.max(1)));
        self.marks.borrow_mut().current = location.as_ref().map(|(path, line)| (path.clone(), line - 1));
        if let Some((path, line)) = location {
            self.open_at(&path, line, frame.column.max(1), window, cx);
        }
        self.refresh_debug_marks(cx);
    }

    /// F5: start under the debugger, or go on when the debugger has paused.
    pub(super) fn start_or_continue(&mut self, cx: &mut Context<Self>) {
        if self.debug.is_paused() {
            self.resume("continue", cx);
        } else {
            self.start(true, cx);
        }
    }

    pub(super) fn step(&mut self, step: Step, cx: &mut Context<Self>) {
        self.resume(step.command(), cx);
    }

    fn resume(&mut self, command: &'static str, cx: &mut Context<Self>) {
        let Some(id) = self.debug.focus else { return };
        let Some(target) = self.debug.target_mut(id) else { return };
        let Some(thread) = target.stopped.take().map(|pause| pause.thread) else { return };
        let request = target.client.request(command, json!({ "threadId": thread }));
        self.clear_stop(cx);
        cx.spawn(async move |this, cx| {
            if let Err(error) = request.await {
                let _ = this.update(cx, |this, cx| this.set_status(format!("Could not {command}: {error:#}"), cx));
            }
        })
        .detach();
    }

    /// Break All: pause every app that runs.
    pub(super) fn pause_debugging(&mut self, cx: &mut Context<Self>) {
        for target in self.debug.targets.iter().filter(|t| t.stopped.is_none()) {
            let client = target.client.clone();
            cx.spawn(async move |_, _| {
                let body = client.request("threads", json!({})).await?;
                let threads: Vec<Thread> = serde_json::from_value(body["threads"].clone())?;
                if let Some(thread) = threads.first() {
                    client.request("pause", json!({ "threadId": thread.id })).await?;
                }
                anyhow::Ok(())
            })
            .detach();
        }
    }

    /// Nothing is paused any more: the editors and the Debug panel stop showing where.
    fn clear_stop(&mut self, cx: &mut Context<Self>) {
        self.marks.borrow_mut().current = None;
        self.refresh_debug_marks(cx);
        if self.debug.is_active() {
            self.status = "Running".into();
            self.debug_panel.update(cx, |panel, cx| panel.clear("Running", cx));
        } else {
            self.debug_panel.update(cx, |panel, cx| panel.clear("Not debugging", cx));
        }
        cx.notify();
    }

    fn fail_debug_target(&mut self, id: usize, error: anyhow::Error, cx: &mut Context<Self>) {
        if let Some(output) = self.debug.target(id).map(|t| t.output.clone()) {
            self.show_debug_error(&output, &error, cx);
        }
        self.end_debug_target(id, cx);
    }

    fn show_debug_error(&mut self, output: &Entity<TerminalView>, error: &anyhow::Error, cx: &mut Context<Self>) {
        let message = format!("Could not debug: {error:#}");
        output.update(cx, |o, cx| o.feed(&format!("\x1b[31m{message}\x1b[0m\n"), cx));
        self.status = message.into();
        cx.notify();
    }

    /// An app under the debugger is over: end its debugger and close its output.
    fn end_debug_target(&mut self, id: usize, cx: &mut Context<Self>) {
        let Some(ix) = self.debug.targets.iter().position(|t| t.id == id) else { return };
        let target = self.debug.targets.remove(ix);
        target.client.kill();
        let exit = target.exit_code.map(Exit::Code).unwrap_or(Exit::Killed);
        target.output.update(cx, |o, cx| o.finish(exit, cx));
        if self.debug.focus == Some(id) {
            self.debug.focus = None;
            self.clear_stop(cx);
        }
    }

    /// The tab of an app under the debugger closed: end the app with it.
    pub(super) fn close_debug_output(&mut self, output: &Entity<TerminalView>, cx: &mut Context<Self>) {
        if let Some(id) = self.debug.targets.iter().find(|t| &t.output == output).map(|t| t.id) {
            self.end_debug_target(id, cx);
        }
    }

    /// Stop: end every debugger and the apps it runs.
    pub(super) fn end_debugging(&mut self, cx: &mut Context<Self>) {
        for target in self.debug.targets.drain(..) {
            target.client.kill();
        }
        self.debug.focus = None;
        self.clear_stop(cx);
    }
}

/// Debugging as agents drive it over MCP.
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

    /// What the debugger shows: the apps under it and, when one is paused, why, its
    /// call stack and the variables of frame `frame` (`depth` levels of members).
    pub fn debug_state(&self, frame: usize, depth: usize) -> anyhow::Result<impl Future<Output = anyhow::Result<Value>> + use<>> {
        let apps: Vec<Value> = self
            .debug
            .targets
            .iter()
            .map(|t| json!({ "name": t.name, "state": t.stopped.as_ref().map_or("running", |_| "paused") }))
            .collect();
        let state = if self.debug.is_paused() {
            "paused"
        } else if !self.debug.targets.is_empty() {
            "running"
        } else if self.debug.is_active() || self.debug_build_running() {
            "starting"
        } else {
            "not debugging"
        };
        let mut report = json!({ "state": state, "apps": apps, "watches": self.watches });
        let locals = self.paused_frame(frame)?;
        let watches = self.watches.clone();
        if let Some((target, pause)) = self.debug.paused().and_then(|t| t.stopped.as_ref().map(|pause| (t, pause))) {
            let frames = pause.frames.as_deref().unwrap_or_default();
            let stack: Vec<Value> = frames
                .iter()
                .enumerate()
                .map(|(index, f)| json!({ "index": index, "name": f.name, "file": f.path(), "line": f.line, "column": f.column }))
                .collect();
            report["paused"] = json!({ "app": target.name, "reason": pause.reason, "thread": pause.thread, "frames": stack, "frame": frame });
        }
        Ok(async move {
            if let Some((client, frame_id)) = locals {
                let variables = debugger::frame_variables(&client, frame_id).await?;
                report["paused"]["locals"] = json!(debugger::variables_json(&client, variables, depth).await);
                report["paused"]["watches"] = json!(evaluate_watches(&client, frame_id, &watches, depth).await);
            }
            Ok(report)
        })
    }

    /// The debugger of the paused app and the id of its frame `frame`; `None` when
    /// nothing is paused or the call stack is empty (or still on its way).
    pub(super) fn paused_frame(&self, frame: usize) -> anyhow::Result<Option<(Rc<DapClient>, i64)>> {
        let Some(target) = self.debug.paused() else { return Ok(None) };
        let frames = target.stopped.as_ref().and_then(|pause| pause.frames.as_deref()).unwrap_or_default();
        if frames.is_empty() {
            return Ok(None);
        }
        let chosen = frames.get(frame).ok_or_else(|| anyhow::anyhow!("No frame {frame}; the call stack has {}", frames.len()))?;
        Ok(Some((target.client.clone(), chosen.id)))
    }

    /// Go on from where the app paused: to the next breakpoint, or one step.
    pub fn mcp_continue(&mut self, step: Option<Step>, cx: &mut Context<Self>) -> anyhow::Result<()> {
        anyhow::ensure!(self.debug.is_paused(), "Not paused; see get_debug_state");
        match step {
            Some(step) => self.step(step, cx),
            None => self.resume("continue", cx),
        }
        Ok(())
    }

    pub fn mcp_pause(&mut self, cx: &mut Context<Self>) -> anyhow::Result<()> {
        anyhow::ensure!(self.debug.targets.iter().any(|t| t.stopped.is_none()), "Nothing runs under the debugger");
        self.pause_debugging(cx);
        Ok(())
    }

    /// Evaluate `expression` in frame `frame` of the paused app.
    pub fn mcp_evaluate(&self, expression: &str, frame: usize, depth: usize) -> anyhow::Result<impl Future<Output = anyhow::Result<Value>> + use<>> {
        let target = self.debug.paused().ok_or_else(|| anyhow::anyhow!("Not paused; see get_debug_state"))?;
        let frames = target.stopped.as_ref().and_then(|pause| pause.frames.as_deref()).unwrap_or_default();
        let frame_id = frames.get(frame).ok_or_else(|| anyhow::anyhow!("No frame {frame}; the call stack has {}", frames.len()))?.id;
        let (client, expression) = (target.client.clone(), expression.to_string());
        Ok(async move { debugger::evaluate(&client, frame_id, &expression, depth).await })
    }
}

/// Replace the breakpoints the debugger has for `path` with `rows`.
fn set_breakpoints(client: &DapClient, path: &Path, rows: impl Iterator<Item = usize>) -> impl std::future::Future<Output = anyhow::Result<Value>> + 'static {
    let breakpoints: Vec<Value> = rows.map(|row| json!({ "line": row + 1 })).collect();
    client.request("setBreakpoints", json!({ "source": { "path": path }, "breakpoints": breakpoints }))
}
