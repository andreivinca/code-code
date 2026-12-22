//! Several apps under the debugger at once, each with an adapter that answers as
//! scripted here.

use std::io::BufReader;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{AdapterSetup, NewSession};
use crate::debugger::{AdapterSession, DapClient};
use crate::framing::{read_message, write_message};
use crate::runtime::{self, Model};
use crate::terminal::TerminalKind;
use crate::workspace::test_support::{scratch_dir, workspace};
use crate::workspace::{DebugState, Step, Workspace, WorkspaceState as _};

/// The debug adapter of an app: it answers every request, and reports what a test says.
struct Adapter {
    /// What it writes to, a whole message at a time: its answers and its reports.
    output: Arc<Mutex<TcpStream>>,
    /// The requests it got, in order.
    asked: Arc<Mutex<Vec<String>>>,
    /// Lets the call stack be answered; one message per request.
    stacks: Sender<()>,
}

impl Adapter {
    /// Put the app `name`, which always pauses at `line` of `file`, under the debugger in `workspace`.
    fn start(workspace: &Model<Workspace>, name: &str, file: &Path, line: usize) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let (client, messages) = DapClient::connect(listener.local_addr().unwrap().port(), Duration::ZERO).unwrap();
        let connection = listener.accept().unwrap().0;
        let input = BufReader::new(connection.try_clone().unwrap());
        let output = Arc::new(Mutex::new(connection));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let (stacks, held) = mpsc::channel();
        let frame = json!({ "id": 1, "name": name, "source": { "path": file }, "line": line, "column": 1 });
        let (answers, log) = (output.clone(), asked.clone());
        std::thread::spawn(move || answer(input, &answers, &log, &held, &frame));
        workspace.update(|w| {
            let tab = w.add_output_terminal(TerminalKind::Run(name.to_string()), name);
            let adapter = AdapterSetup { id: "scripted".into(), exception_filters: Vec::new(), skipped_scopes: Vec::new() };
            let started = AdapterSession { client, messages, server: None };
            w.begin_debug_session(NewSession { name: name.into(), output: tab, root: None, started, adapter, request: "launch".into(), arguments: json!({}) });
        });
        Self { output, asked, stacks }
    }

    fn report(&self, event: &str, body: Value) {
        write_message(&mut *self.output.lock().unwrap(), &json!({ "type": "event", "event": event, "body": body })).unwrap();
    }

    /// The app hits its breakpoint; its call stack waits for [`Self::send_stack`].
    fn stop(&self) {
        self.report("stopped", json!({ "reason": "breakpoint", "threadId": 1 }));
    }

    fn send_stack(&self) {
        self.stacks.send(()).unwrap();
    }

    fn was_asked(&self, command: &str) -> usize {
        self.asked.lock().unwrap().iter().filter(|asked| *asked == command).count()
    }
}

/// Answer on `output` what the client asks on `input` until it closes, noting each
/// request in `log`.
fn answer(mut input: BufReader<TcpStream>, output: &Mutex<TcpStream>, log: &Mutex<Vec<String>>, held: &Receiver<()>, frame: &Value) {
    while let Ok(Some(request)) = read_message(&mut input) {
        let command = request["command"].as_str().unwrap().to_string();
        let body = match command.as_str() {
            "stackTrace" => {
                let _ = held.recv();
                json!({ "stackFrames": [frame] })
            }
            "scopes" => json!({ "scopes": [] }),
            _ => json!({}),
        };
        log.lock().unwrap().push(command);
        let answer = json!({ "type": "response", "request_seq": request["seq"], "success": true, "body": body });
        if write_message(&mut *output.lock().unwrap(), &answer).is_err() {
            return;
        }
    }
}

/// Two apps under the debugger, an API and a worker, with a source file each.
struct Apps {
    workspace: Model<Workspace>,
    dir: PathBuf,
    api: Adapter,
    worker: Adapter,
}

impl Apps {
    fn start(test: &str) -> Self {
        let dir = scratch_dir(test);
        let source = |name: &str| {
            let file = dir.join(name);
            std::fs::write(&file, "one\ntwo\nthree\nfour\n").unwrap();
            file
        };
        let workspace = workspace();
        let api = Adapter::start(&workspace, "api", &source("api.rs"), 2);
        let worker = Adapter::start(&workspace, "worker", &source("worker.rs"), 3);
        Self { workspace, dir, api, worker }
    }

    /// Both hit their breakpoint, the worker last.
    fn both_paused(test: &str) -> Self {
        let apps = Self::start(test);
        apps.api.stop();
        apps.api.send_stack();
        apps.until("the api shows", |w| shown(w) == Some(("api".into(), 2)));
        apps.worker.stop();
        apps.worker.send_stack();
        apps.until("the worker shows", |w| shown(w) == Some(("worker".into(), 3)));
        apps
    }

    fn until(&self, what: &str, ready: impl Fn(&Workspace) -> bool) {
        runtime::block_on(async {
            let start = Instant::now();
            while !ready(&self.workspace.read()) {
                assert!(start.elapsed() < Duration::from_secs(10), "never: {what}");
                runtime::sleep(Duration::from_millis(5)).await;
            }
        });
    }
}

impl Drop for Apps {
    fn drop(&mut self) {
        self.workspace.update(|w| w.stop());
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The app that is paused and the line it paused at, one-based, once the Debug tab, the
/// editor's mark and the tools all say so.
fn shown(workspace: &Workspace) -> Option<(String, usize)> {
    let app = workspace.debug_status().paused?.app;
    let (file, row) = workspace.marks.current.clone()?;
    let in_tab = workspace.debug_view.frames().first()?.name == app;
    let in_editor = file.file_stem()?.to_str()? == app;
    (in_tab && in_editor).then_some((app, row + 1))
}

#[test]
fn continue_goes_on_with_one_app_and_shows_the_other_that_is_paused() {
    let apps = Apps::both_paused("debug-continue");
    apps.workspace.update(|w| w.start_or_continue());
    apps.until("the api shows again", |w| shown(w) == Some(("api".into(), 2)));
    assert_eq!(apps.workspace.read().status(), "Paused at a breakpoint");
    apps.until("the worker goes on", |_| apps.worker.was_asked("continue") == 1);
    assert_eq!(apps.api.was_asked("continue"), 0);

    apps.workspace.update(|w| w.start_or_continue());
    apps.until("the api goes on", |_| apps.api.was_asked("continue") == 1);
    let workspace = apps.workspace.read();
    assert_eq!((workspace.debug_status().state, shown(&workspace)), (DebugState::Running, None));
    assert_eq!(apps.worker.was_asked("continue"), 1);
}

#[test]
fn a_step_stays_with_its_app() {
    let apps = Apps::both_paused("debug-step");
    apps.workspace.update(|w| w.continue_debugging(Some(Step::Over))).unwrap();
    assert_eq!(shown(&apps.workspace.read()), None);
    apps.until("the worker steps", |_| apps.worker.was_asked("next") == 1);
    apps.worker.report("continued", json!({ "threadId": 1 }));
    apps.worker.stop();
    apps.worker.send_stack();
    apps.until("the worker shows again", |w| shown(w) == Some(("worker".into(), 3)));
}

#[test]
fn an_app_that_ends_leaves_the_other_that_is_paused_on_show() {
    let apps = Apps::both_paused("debug-end");
    apps.worker.report("terminated", json!({}));
    apps.until("the api shows", |w| shown(w) == Some(("api".into(), 2)));
}

#[test]
fn an_app_that_ends_in_a_step_leaves_the_other_that_is_paused_on_show() {
    let apps = Apps::both_paused("debug-end-in-step");
    apps.workspace.update(|w| w.continue_debugging(Some(Step::Out))).unwrap();
    apps.worker.report("terminated", json!({}));
    apps.until("the api shows", |w| shown(w) == Some(("api".into(), 2)));
}

#[test]
fn an_app_that_goes_on_by_itself_leaves_the_other_that_is_paused_on_show() {
    let apps = Apps::both_paused("debug-continued");
    apps.worker.report("continued", json!({ "threadId": 1 }));
    apps.until("the api shows", |w| shown(w) == Some(("api".into(), 2)));
}

#[test]
fn a_call_stack_that_comes_while_another_app_shows_is_kept_for_later() {
    let apps = Apps::start("debug-late-stack");
    apps.api.stop();
    apps.until("the api paused", |w| w.is_paused());
    apps.worker.stop();
    apps.worker.send_stack();
    apps.until("the worker shows", |w| shown(w) == Some(("worker".into(), 3)));
    apps.api.send_stack();
    apps.until("the api answered", |_| apps.api.was_asked("stackTrace") == 1);
    assert_eq!(shown(&apps.workspace.read()), Some(("worker".into(), 3)));

    apps.workspace.update(|w| w.start_or_continue());
    apps.until("the api shows", |w| shown(w) == Some(("api".into(), 2)));
}
