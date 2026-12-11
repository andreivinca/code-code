//! Debugging: the apps F5 starts under their debugger, what the debugger reports
//! about them, and pausing, stepping and continuing them.

use std::future::Future;
use std::path::Path;
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::debug_watches::{WatchValue, evaluate_watches};
use super::{RunState, Workspace};
use crate::debugger::{self, AdapterServer, AdapterSession, DapClient, DapMessage, Inspected, StackFrame, Stopped, Thread};
use crate::plugin::DebugSetup;
use crate::events::TerminalId;
use crate::runtime;
use crate::terminal::{Exit, TerminalKind};

/// One debug session: an app under the debugger, or one of the processes it
/// started when its adapter debugs those in sessions of their own.
struct DebugTarget {
    id: usize,
    name: String,
    client: Rc<DapClient>,
    /// The app's first session, which the others belong to; its own id for that one.
    root: usize,
    /// The tab that shows the app's output.
    output: TerminalId,
    /// Set while the app is paused.
    stopped: Option<Pause>,
    exit_code: Option<i32>,
    /// What its plugin set the adapter up with, which the app's other sessions use too.
    adapter: AdapterSetup,
    /// The adapter serving the app's sessions over TCP, held by its first session.
    server: Option<AdapterServer>,
}

/// What every session of an app tells the adapter.
#[derive(Clone)]
struct AdapterSetup {
    /// The `adapterID` of the `initialize` request.
    id: String,
    /// The exception breakpoint filters its plugin asked for.
    exception_filters: Vec<String>,
    /// The scopes whose variables are not shown, which its plugin named.
    skipped_scopes: Vec<String>,
}

/// A session to begin: its adapter, and how it launches (or attaches to) its program.
struct NewSession {
    name: String,
    output: TerminalId,
    /// The app's first session; `None` for that one itself.
    root: Option<usize>,
    started: AdapterSession,
    adapter: AdapterSetup,
    /// `launch` or `attach`.
    request: String,
    arguments: Value,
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

/// What the debugger is doing in a workspace.
pub struct DebugStatus {
    /// `paused`, `running`, `starting` or `not debugging`.
    pub state: &'static str,
    pub apps: Vec<DebugApp>,
    pub paused: Option<PausedApp>,
}

impl Workspace {
    /// Start the app `name` under its debugger once `setup` has it ready (a download,
    /// a question to the build tool). Its output goes to a tab of its own.
    pub(super) fn start_debugging(&mut self, name: &str, setup: DebugSetup) {
        let output = self.add_output_terminal(TerminalKind::Run(name.to_string()), name);
        self.debug.starting += 1;
        if let Some(notice) = setup.notice {
            self.feed_terminal(output, &format!("\x1b[90m{notice}\x1b[0m\n"));
        }
        let prepare = setup.prepare;
        let started = runtime::background(move || {
            let launch = prepare()?;
            let session = debugger::start_adapter(&launch.adapter)?;
            Ok((launch, session))
        });
        let this = self.this.clone();
        let name = name.to_string();
        runtime::spawn(async move {
            let started = started.await;
            let _ = this.update(|this| {
                this.debug.starting -= 1;
                // Stopped, or its tab closed, while the debugger downloaded or MSBuild answered.
                if !this.terminal(output).is_some_and(|t| t.is_running()) {
                    return;
                }
                match started {
                    Ok((launch, started)) => {
                        let adapter = AdapterSetup { id: launch.adapter_id, exception_filters: launch.exception_filters, skipped_scopes: launch.skipped_scopes };
                        let request = "launch".to_string();
                        this.begin_debug_session(NewSession { name, output, root: None, started, adapter, request, arguments: launch.launch });
                    }
                    Err(error) => {
                        this.show_debug_error(output, &error);
                        this.finish_terminal(output, Exit::Killed);
                    }
                }
            });
        })
        .detach();
    }

    /// Hear what the session's adapter sends, then initialize it and launch its program.
    fn begin_debug_session(&mut self, session: NewSession) {
        let NewSession { name, output, root, started, adapter, request, arguments } = session;
        let client = Rc::new(started.client);
        let id = self.debug.next_id;
        self.debug.next_id += 1;
        let adapter_id = adapter.id.clone();
        let target = DebugTarget {
            id,
            name,
            client: client.clone(),
            root: root.unwrap_or(id),
            output,
            stopped: None,
            exit_code: None,
            adapter,
            server: started.server,
        };
        self.debug.targets.push(target);

        // The messages stop when the session ends (or is killed); the app is over then.
        let (this, messages) = (self.this.clone(), started.messages);
        runtime::spawn(async move {
            while let Ok(message) = messages.recv().await {
                if this.update(|this| this.on_debug_message(id, message)).is_err() {
                    return;
                }
            }
            let _ = this.update(|this| this.end_debug_target(id));
        })
        .detach();

        let this = self.this.clone();
        runtime::spawn(async move {
            let initialize = json!({
                "clientID": "code-code",
                "clientName": "code-code",
                "adapterID": adapter_id,
                "linesStartAt1": true,
                "columnsStartAt1": true,
                "pathFormat": "path",
                "supportsStartDebuggingRequest": true,
            });
            let launched = async {
                client.request("initialize", initialize).await?;
                client.request(&request, arguments).await
            };
            if let Err(error) = launched.await {
                let _ = this.update(|this| this.fail_debug_target(id, error));
            }
        })
        .detach();
        self.changed();
    }

    fn on_debug_message(&mut self, id: usize, message: DapMessage) {
        match message {
            DapMessage::Event { name, body } => self.on_debug_event(id, &name, body),
            DapMessage::Request { seq, command, arguments } => self.on_debug_request(id, seq, &command, &arguments),
        }
    }

    /// The adapter asks something of code-code: a session of its own for a process
    /// the app started, which shares the app's output.
    fn on_debug_request(&mut self, id: usize, seq: i64, command: &str, arguments: &Value) {
        let Some(parent) = self.debug.target(id) else { return };
        let client = parent.client.clone();
        if command != "startDebugging" {
            client.respond(seq, command, Err(format!("code-code does not support '{command}'")));
            return;
        }
        let (root, output, adapter) = (parent.root, parent.output, parent.adapter.clone());
        let name = arguments["configuration"]["name"].as_str().map_or_else(|| parent.name.clone(), str::to_string);
        let port = self.debug.target(root).and_then(|t| t.server.as_ref()).map(AdapterServer::port);
        let connected = match port {
            Some(port) => DapClient::connect(port, std::time::Duration::ZERO).map_err(|error| format!("{error:#}")),
            None => Err("The debugger does not serve sessions of its own".to_string()),
        };
        match connected {
            Ok((child, messages)) => {
                client.respond(seq, command, Ok(json!({})));
                let started = AdapterSession { client: child, messages, server: None };
                let request = arguments["request"].as_str().unwrap_or("launch").to_string();
                let arguments = arguments["configuration"].clone();
                self.begin_debug_session(NewSession { name, output, root: Some(root), started, adapter, request, arguments });
            }
            Err(error) => client.respond(seq, command, Err(error)),
        }
    }

    fn on_debug_event(&mut self, id: usize, name: &str, body: Value) {
        match name {
            "initialized" => self.configure_debug_target(id),
            "output" => self.on_debug_output(id, &body),
            "stopped" => {
                if let Ok(stopped) = serde_json::from_value::<Stopped>(body) {
                    self.on_stopped(id, stopped);
                }
            }
            "continued" => {
                if let Some(target) = self.debug.target_mut(id) {
                    target.stopped = None;
                }
                if self.debug.focus == Some(id) {
                    self.clear_stop();
                }
            }
            "exited" => {
                let root = self.debug.target(id).map(|t| t.root);
                if let Some(target) = root.and_then(|root| self.debug.target_mut(root)) {
                    target.exit_code = body["exitCode"].as_i64().map(|code| code as i32);
                }
            }
            "terminated" => self.end_debug_target(id),
            _ => {}
        }
    }

    /// The debugger is ready for the breakpoints; the app starts once it has them.
    fn configure_debug_target(&mut self, id: usize) {
        let Some((client, filters)) = self.debug.target(id).map(|t| (t.client.clone(), t.adapter.exception_filters.clone())) else { return };
        let breakpoints: Vec<_> = self.marks.breakpoints.files().map(|(path, rows)| set_breakpoints(&client, path, rows.iter().copied())).collect();
        let exceptions = client.request("setExceptionBreakpoints", json!({ "filters": filters }));
        let this = self.this.clone();
        runtime::spawn(async move {
            // A breakpoint in a file the app does not use is no reason to fail.
            for breakpoints in breakpoints {
                let _ = breakpoints.await;
            }
            let _ = exceptions.await;
            if let Err(error) = client.request("configurationDone", json!({})).await {
                let _ = this.update(|this| this.fail_debug_target(id, error));
            }
        })
        .detach();
    }

    /// Tell every app under the debugger about `path`'s breakpoints now.
    pub(super) fn send_breakpoints(&self, path: &Path) {
        let rows: Vec<usize> = self.marks.breakpoints.rows(path).map(|r| r.iter().copied().collect()).unwrap_or_default();
        for target in &self.debug.targets {
            let request = set_breakpoints(&target.client, path, rows.iter().copied());
            runtime::spawn(async move {
                let _ = request.await;
            })
            .detach();
        }
    }

    fn on_debug_output(&mut self, id: usize, body: &Value) {
        let Some(target) = self.debug.target(id) else { return };
        let text = body["output"].as_str().unwrap_or_default();
        let text = match body["category"].as_str().unwrap_or("console") {
            "stdout" | "stderr" => text.to_string(),
            "telemetry" => return,
            // The debugger's own messages, dimmed.
            _ => format!("\x1b[90m{text}\x1b[0m"),
        };
        let output = target.output;
        self.feed_terminal(output, &text);
    }

    /// A thread hit a breakpoint, finished a step or threw: show where it is.
    fn on_stopped(&mut self, id: usize, stopped: Stopped) {
        let Some(thread) = stopped.thread_id else { return };
        let Some(target) = self.debug.target_mut(id) else { return };
        target.stopped = Some(Pause { thread, reason: "Paused".into(), frames: None });
        let client = target.client.clone();
        self.debug.focus = Some(id);
        self.changed();
        let stack = client.request("stackTrace", json!({ "threadId": thread, "startFrame": 0, "levels": 200 }));
        let exception = (stopped.reason == "exception").then(|| client.request("exceptionInfo", json!({ "threadId": thread })));
        let this = self.this.clone();
        runtime::spawn(async move {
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
            let _ = this.update(|this| {
                // It may have gone on (or ended) while the stack was on its way.
                if this.debug.focus != Some(id) {
                    return;
                }
                let Some(target) = this.debug.target_mut(id) else { return };
                let skipped_scopes = target.adapter.skipped_scopes.clone();
                let Some(pause) = target.stopped.as_mut() else { return };
                pause.reason = status.clone();
                pause.frames = Some(frames.clone());
                this.status = status;
                this.show_stop(client, skipped_scopes, frames);
                this.show_debug_tab();
            });
        })
        .detach();
    }

    /// The Debug tab chose a frame: show its statement.
    pub(super) fn show_frame(&mut self, frame: &StackFrame) {
        let location = frame.path().filter(|p| p.is_file()).map(|p| (p.clone(), frame.line.max(1)));
        self.marks.current = location.as_ref().map(|(path, line)| (path.clone(), line - 1));
        if let Some((path, line)) = location {
            self.open_at(&path, line, frame.column.max(1));
        }
        self.refresh_debug_marks();
    }

    /// F5: start under the debugger, or go on when the debugger has paused.
    pub fn start_or_continue(&mut self) {
        if self.debug.is_paused() {
            self.resume("continue");
        } else {
            let _ = self.start(true);
        }
    }

    fn resume(&mut self, command: &'static str) {
        let Some(id) = self.debug.focus else { return };
        let Some(target) = self.debug.target_mut(id) else { return };
        let Some(thread) = target.stopped.take().map(|pause| pause.thread) else { return };
        let request = target.client.request(command, json!({ "threadId": thread }));
        self.clear_stop();
        let this = self.this.clone();
        runtime::spawn(async move {
            if let Err(error) = request.await {
                let _ = this.update(|this| this.report_error(format!("Could not {command}: {error:#}")));
            }
        })
        .detach();
    }

    /// Nothing is paused any more: the editors and the Debug tab stop showing where.
    fn clear_stop(&mut self) {
        self.marks.current = None;
        self.refresh_debug_marks();
        if self.debug.is_active() {
            self.status = "Running".into();
            self.clear_debug_view("Running");
        } else {
            self.clear_debug_view("Not debugging");
        }
        self.changed();
    }

    fn fail_debug_target(&mut self, id: usize, error: anyhow::Error) {
        if let Some(output) = self.debug.target(id).map(|t| t.output) {
            self.show_debug_error(output, &error);
        }
        self.end_debug_target(id);
    }

    fn show_debug_error(&mut self, output: TerminalId, error: &anyhow::Error) {
        let message = format!("Could not debug: {error:#}");
        self.feed_terminal(output, &format!("\x1b[31m{message}\x1b[0m\n"));
        self.report_error(message);
    }

    /// A debug session is over. When it is the app's first one, the app is: end its
    /// other sessions and its debugger, and close its output.
    fn end_debug_target(&mut self, id: usize) {
        let Some(target) = self.remove_debug_session(id) else { return };
        if target.root == id {
            let others: Vec<usize> = self.debug.targets.iter().filter(|t| t.root == id).map(|t| t.id).collect();
            for other in others {
                self.remove_debug_session(other);
            }
            let exit = target.exit_code.map(Exit::Code).unwrap_or(Exit::Killed);
            let output = target.output;
            // Ends the adapter's server, and the programs it debugs with it.
            drop(target);
            // Last, as the app's end may end the run and say so in the status bar.
            self.finish_terminal(output, exit);
        }
        self.changed();
    }

    /// Forget session `id` and end it.
    fn remove_debug_session(&mut self, id: usize) -> Option<DebugTarget> {
        let ix = self.debug.targets.iter().position(|t| t.id == id)?;
        let target = self.debug.targets.remove(ix);
        target.client.kill();
        if self.debug.focus == Some(id) {
            self.debug.focus = None;
            self.clear_stop();
        }
        Some(target)
    }

    /// The tab of an app under the debugger closed: end the app with it.
    pub(super) fn close_debug_output(&mut self, output: TerminalId) {
        if let Some(id) = self.debug.targets.iter().find(|t| t.output == output && t.root == t.id).map(|t| t.id) {
            self.end_debug_target(id);
        }
    }

    /// Stop: end every debugger and the apps it runs.
    pub(super) fn end_debugging(&mut self) {
        for target in self.debug.targets.drain(..) {
            target.client.kill();
        }
        self.debug.focus = None;
        self.clear_stop();
    }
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
            "paused"
        } else if !self.debug.targets.is_empty() {
            "running"
        } else if self.debug.is_active() || self.debug_build_running() {
            "starting"
        } else {
            "not debugging"
        };
        let paused = self.debug.paused().and_then(|target| {
            let pause = target.stopped.as_ref()?;
            Some(PausedApp { app: target.name.clone(), reason: pause.reason.clone(), thread: pause.thread, frames: pause.frames.clone().unwrap_or_default() })
        });
        DebugStatus { state, apps, paused }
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

    /// The variables of frame `frame` of the paused app and the watches' values there
    /// (`depth` levels of members); `None` when nothing is paused or the call stack is empty.
    pub fn frame_values(&self, frame: usize, depth: usize) -> anyhow::Result<impl Future<Output = anyhow::Result<Option<FrameValues>>> + use<>> {
        let at = self.paused_frame(frame)?;
        let skipped_scopes = self.debug.paused().map(|target| target.adapter.skipped_scopes.clone()).unwrap_or_default();
        let watches = self.watches.clone();
        Ok(async move {
            let Some((client, frame_id)) = at else {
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
