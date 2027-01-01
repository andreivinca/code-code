//! What happened in this engine's projects, kept for agents that wait for it:
//! builds that started and finished, apps that started and ended, the debugger
//! pausing, shells closing, files getting unsaved changes or saved, branches
//! switched, apps ready in the browser, errors shown to the user, the language
//! server finding more or fewer problems in the code, test runs that ended; and in the chat's threads
//! while they are watched: work finished, failed or needing an answer.
//!
//! The engine only says that a workspace changed. The activity log reads the
//! workspace then, compares it with what it read before and logs the difference.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::Duration;

use smol::channel::Receiver;

use super::Ide;
use crate::events::{Event, TerminalId, TestRunId, WorkspaceId};
use crate::runtime::{self, Model};
use crate::terminal::{Exit, TerminalKind};
use crate::workspace::{TestCounts, TestRun, TestRunEnd, Workspace, WorkspaceState as _};

/// Happenings kept; older ones are dropped.
const KEPT: usize = 1000;
/// How long the log lets a burst of changes (typing, a build's output) settle before reading.
const SETTLE: Duration = Duration::from_millis(150);

/// Something that happened, numbered in the order it happened.
#[derive(Clone, Debug)]
pub struct Happening {
    /// Grows by one with every happening.
    pub seq: u64,
    /// The project it happened in: its path; `None` when no project says.
    pub project: Option<PathBuf>,
    /// The workspace it happened in; `None` when it happened in none.
    pub workspace: Option<WorkspaceId>,
    pub what: What,
}

/// What happened.
#[derive(Clone, Debug, PartialEq)]
pub enum What {
    BuildStarted { terminal: TerminalId },
    /// A build ended: how its process exited and what it printed.
    BuildFinished { terminal: TerminalId, exit: Exit, errors: usize, warnings: usize },
    AppStarted { terminal: TerminalId, app: String },
    AppExited { terminal: TerminalId, app: String, exit: Exit },
    /// An app asks for this page to be opened: it is ready.
    AppReady { url: String },
    /// The debugger paused an app; `file` and `line` say where, once known.
    DebuggerPaused { app: String, reason: String, file: Option<PathBuf>, line: usize },
    DebuggerResumed,
    /// A shell's tab closed: its program ended, or someone closed it.
    TerminalClosed { terminal: TerminalId, title: String },
    /// A file got changes not saved yet, typed in a window or made by an agent.
    FileEdited { path: PathBuf },
    FileSaved { path: PathBuf },
    BranchSwitched { branch: Option<String> },
    /// The language server finds this many errors and warnings in the code now, not
    /// as many as before.
    DiagnosticsChanged { errors: usize, warnings: usize },
    /// Something failed, and the user was shown it.
    Error { title: String, message: String },
    /// A test run ended, with this many tests ended each way.
    TestRunEnded { run: TestRunId, command: String, end: TestRunEnd, counts: TestCounts },
    /// The agent of a chat's thread ended its turn: done, or `stopped`. `outcome` is what
    /// it reported of its work (`done`, `partial`...), when it did.
    ThreadFinished { thread: HappenedThread, outcome: Option<String>, stopped: bool },
    /// The turn of a chat's thread failed.
    ThreadFailed { thread: HappenedThread, error: String },
    /// The agent of a chat's thread waits for approvals or answers: these.
    ThreadNeedsAnswer { thread: HappenedThread, requests: Vec<String> },
}

/// The chat's thread something happened in.
#[derive(Clone, Debug, PartialEq)]
pub struct HappenedThread {
    pub id: String,
    pub title: String,
    /// The thread whose agent started it, if one did.
    pub spawned_by: Option<String>,
}

/// The log of what happened, the newest last.
#[derive(Default)]
pub struct Activity {
    kept: VecDeque<Happening>,
    next: u64,
    seen: HashMap<WorkspaceId, Snapshot>,
}

impl Activity {
    /// The number the next happening gets: what has happened so far is below it.
    pub fn next_seq(&self) -> u64 {
        self.next
    }

    /// The happenings from `seq` on that are still kept.
    pub fn since(&self, seq: u64) -> impl Iterator<Item = &Happening> {
        self.kept.iter().filter(move |happening| happening.seq >= seq)
    }

    /// The number of the oldest happening still kept.
    pub fn oldest_seq(&self) -> u64 {
        self.kept.front().map_or(self.next, |happening| happening.seq)
    }

    /// Capture the initial state before a caller can edit a newly opened workspace.
    pub(super) fn opened(&mut self, workspace: &Workspace) {
        self.seen.insert(workspace.id(), Snapshot::of(workspace));
    }

    /// Log that `what` happened in `project`, in `workspace` when it happened in one.
    pub fn log(&mut self, workspace: Option<WorkspaceId>, project: Option<PathBuf>, what: What) {
        if self.kept.len() == KEPT {
            self.kept.pop_front();
        }
        self.kept.push_back(Happening { seq: self.next, project, workspace, what });
        self.next += 1;
    }

    /// Log what `batch` says happened in `workspaces`: the pages apps asked for, what
    /// failed, then what changed since the last snapshot of each workspace.
    fn record(&mut self, batch: Batch, workspaces: &[Model<Workspace>]) {
        self.seen.retain(|id, _| workspaces.iter().any(|w| w.read().id() == *id));
        for url in batch.urls {
            self.log(None, None, What::AppReady { url });
        }
        for failure in batch.errors {
            let failed_in = workspaces.iter().find(|w| Some(w.read().id()) == failure.workspace);
            let project = failed_in.and_then(|w| w.read().project_info().map(|project| project.path.clone()));
            self.log(failure.workspace, project, failure.what);
        }
        for workspace in workspaces.iter().filter(|w| batch.changed.contains(&w.read().id())) {
            let workspace = workspace.read();
            let now = Snapshot::of(&workspace);
            if let Some(before) = self.seen.get(&workspace.id()) {
                for what in now.since(before) {
                    self.log(Some(workspace.id()), workspace.project_info().map(|project| project.path.clone()), what);
                }
            }
            self.seen.insert(workspace.id(), now);
        }
    }
}

/// The events of a burst, read together once it settled.
struct Batch {
    /// The workspaces that changed, each once, in the order they first did.
    changed: Vec<WorkspaceId>,
    /// The pages apps asked to be opened.
    urls: Vec<String>,
    /// What failed.
    errors: Vec<Failure>,
}

/// Something that failed, and the workspace it failed in, if any.
struct Failure {
    workspace: Option<WorkspaceId>,
    what: What,
}

impl Batch {
    /// `first` and every event waiting in `events` behind it.
    fn drain(first: Event, events: &Receiver<Event>) -> Self {
        let mut batch = Self { changed: Vec::new(), urls: Vec::new(), errors: Vec::new() };
        for event in std::iter::once(first).chain(std::iter::from_fn(|| events.try_recv().ok())) {
            match event {
                Event::WorkspaceChanged(id) | Event::TerminalChanged { workspace: id, .. } => {
                    if !batch.changed.contains(&id) {
                        batch.changed.push(id);
                    }
                }
                Event::OpenUrl(url) => batch.urls.push(url),
                Event::Error { workspace, title, message } => batch.errors.push(Failure { workspace, what: What::Error { title, message } }),
                _ => {}
            }
        }
        batch
    }
}

/// Keep `activity` for the projects of `ide`, for as long as both are there.
pub(super) fn watch(ide: &Model<Ide>, activity: &Model<Activity>) {
    let events = ide.read().events().subscribe();
    let (ide, activity) = (ide.downgrade(), activity.downgrade());
    runtime::spawn(async move {
        while let Ok(first) = events.recv().await {
            runtime::sleep(SETTLE).await;
            let batch = Batch::drain(first, &events);
            let (Some(ide), Some(activity)) = (ide.upgrade(), activity.upgrade()) else {
                return;
            };
            let workspaces = ide.read().loaded_here();
            activity.update(|activity| activity.record(batch, &workspaces));
        }
    })
    .detach();
}

/// What the log compares of a workspace.
struct Snapshot {
    terminals: Vec<TerminalState>,
    /// The paused app, why, and where: file and line.
    paused: Option<Pause>,
    /// The files with unsaved changes.
    unsaved: Vec<PathBuf>,
    branch: Option<String>,
    build_counts: (usize, usize),
    /// The errors and warnings the language server finds in the code.
    live_counts: (usize, usize),
    ended_tests: Vec<EndedTests>,
}

/// A test run that ended, as the log tells of it.
struct EndedTests {
    run: TestRunId,
    command: String,
    end: TestRunEnd,
    counts: TestCounts,
}

impl EndedTests {
    fn of(run: &TestRun) -> Option<Self> {
        run.end().map(|end| Self { run: run.id(), command: run.command().to_string(), end: end.clone(), counts: run.counts() })
    }
}

/// An app the debugger paused, as the log compares it.
#[derive(Clone, PartialEq)]
struct Pause {
    app: String,
    /// Why it paused, as the debugger says.
    reason: String,
    /// The file of the frame it paused in, once known.
    file: Option<PathBuf>,
    line: usize,
}

/// A terminal tab as the log compares it.
struct TerminalState {
    id: TerminalId,
    kind: TerminalKind,
    title: String,
    exit: Option<Exit>,
}

impl Snapshot {
    fn of(workspace: &Workspace) -> Self {
        let terminals = workspace
            .terminal_tabs()
            .iter()
            .map(|tab| TerminalState { id: tab.id, kind: tab.kind.clone(), title: tab.title.clone(), exit: tab.exit })
            .collect();
        let paused = workspace.debug_status().paused.map(|paused| {
            let top = paused.frames.first();
            let file = top.and_then(|frame| frame.path().cloned());
            Pause { app: paused.app, reason: paused.reason, file, line: top.map_or(0, |frame| frame.line) }
        });
        Self {
            terminals,
            paused,
            unsaved: workspace.buffers().filter(|doc| doc.is_dirty()).map(|doc| doc.path.clone()).collect(),
            branch: workspace.branch().map(str::to_string),
            build_counts: workspace.last_build_counts(),
            live_counts: workspace.live_diagnostic_counts(),
            ended_tests: workspace.test_runs().iter().filter_map(EndedTests::of).collect(),
        }
    }

    /// What happened between `before` and this snapshot.
    fn since(&self, before: &Snapshot) -> Vec<What> {
        let mut happened = Vec::new();
        for terminal in &self.terminals {
            let earlier = before.terminals.iter().find(|t| t.id == terminal.id);
            if earlier.is_none() {
                happened.extend(terminal.started());
            }
            if let Some(exit) = terminal.exit.filter(|_| earlier.is_none_or(|t| t.exit.is_none())) {
                happened.extend(terminal.ended(exit, self.build_counts));
            }
        }
        for gone in before.terminals.iter().filter(|t| !self.terminals.iter().any(|now| now.id == t.id)) {
            match (&gone.kind, gone.exit) {
                (TerminalKind::Shell, _) => happened.push(What::TerminalClosed { terminal: gone.id, title: gone.title.clone() }),
                (_, None) => happened.extend(gone.ended(Exit::Killed, self.build_counts)),
                (_, Some(_)) => {}
            }
        }
        if self.paused != before.paused {
            happened.push(match self.paused.clone() {
                Some(Pause { app, reason, file, line }) => What::DebuggerPaused { app, reason, file, line },
                None => What::DebuggerResumed,
            });
        }
        for path in self.unsaved.iter().filter(|path| !before.unsaved.contains(path)) {
            happened.push(What::FileEdited { path: path.clone() });
        }
        for path in before.unsaved.iter().filter(|path| !self.unsaved.contains(path)) {
            happened.push(What::FileSaved { path: path.clone() });
        }
        if self.branch != before.branch {
            happened.push(What::BranchSwitched { branch: self.branch.clone() });
        }
        if self.live_counts != before.live_counts {
            happened.push(What::DiagnosticsChanged { errors: self.live_counts.0, warnings: self.live_counts.1 });
        }
        for ended in self.ended_tests.iter().filter(|ended| !before.ended_tests.iter().any(|known| known.run == ended.run)) {
            happened.push(What::TestRunEnded { run: ended.run, command: ended.command.clone(), end: ended.end.clone(), counts: ended.counts });
        }
        happened
    }
}

impl TerminalState {
    /// What a terminal starting means; nothing for a shell.
    fn started(&self) -> Option<What> {
        match &self.kind {
            TerminalKind::Build => Some(What::BuildStarted { terminal: self.id }),
            TerminalKind::Run(app) => Some(What::AppStarted { terminal: self.id, app: app.clone() }),
            TerminalKind::Shell | TerminalKind::Tests => None,
        }
    }

    /// What a terminal ending with `exit` means; a build's counts are `build_counts`.
    /// A shell's ending shows as its tab closing; a test run is told of by itself.
    fn ended(&self, exit: Exit, build_counts: (usize, usize)) -> Option<What> {
        let terminal = self.id;
        match &self.kind {
            TerminalKind::Build => Some(What::BuildFinished { terminal, exit, errors: build_counts.0, warnings: build_counts.1 }),
            TerminalKind::Run(app) => Some(What::AppExited { terminal, app: app.clone(), exit }),
            TerminalKind::Shell => Some(What::TerminalClosed { terminal, title: self.title.clone() }),
            TerminalKind::Tests => None,
        }
    }
}
