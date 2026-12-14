//! The chats' terminal threads in the window: the engine keeps the list, and each
//! thread's shell is a terminal of the project that serves the chat, which the chat
//! shows under the thread's header.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

use agent_chat_ui::chat::{TerminalThread, TerminalThreads};
use code_code_core::Ide;
use code_code_core::runtime::Model;
use code_code_core::state;
use code_code_core::workspace::Command;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, v_flex};
use gpui_kit::*;

use super::Shell;
use crate::workspace::WorkspaceView;

/// The terminal threads of the chat of a folder of a machine.
pub(super) struct ChatTerminalThreads {
    shell: WeakEntity<Shell>,
    /// The engine, which keeps the terminal threads and knows which are closed.
    ide: Model<Ide>,
    /// The machine the chat's agents work on; `None` for this one.
    machine: Option<String>,
    /// The chat's folder there.
    dir: String,
    /// The view of each thread's shell, once the chat showed it.
    shells: RefCell<HashMap<String, Entity<ThreadShell>>>,
}

impl ChatTerminalThreads {
    /// The terminal threads of the chat of folder `dir` on `machine` (this one for
    /// `None`), as `ide` keeps them, whose shells are terminals of the projects `shell`
    /// shows.
    pub(super) fn new(shell: WeakEntity<Shell>, ide: Model<Ide>, machine: Option<String>, dir: String) -> Self {
        Self { shell, ide, machine, dir, shells: RefCell::new(HashMap::new()) }
    }
}

/// A terminal thread the engine keeps, as the chat lists it; `closed` when its shell
/// ended with an earlier run.
fn listed(thread: state::TerminalThread, closed: bool) -> TerminalThread {
    TerminalThread { id: thread.id, title: thread.title, created_at_ms: thread.created_at_ms, closed }
}

impl TerminalThreads for ChatTerminalThreads {
    fn list(&self, _: &App) -> Vec<TerminalThread> {
        let ide = self.ide.read();
        ide.terminal_threads(self.machine.as_deref(), &self.dir)
            .into_iter()
            .map(|thread| {
                let closed = ide.is_terminal_thread_closed(&thread);
                listed(thread, closed)
            })
            .collect()
    }

    fn add(&self, cx: &mut App) -> Option<TerminalThread> {
        let (machine, dir) = (self.machine.as_deref(), self.dir.as_str());
        self.shell.update(cx, |shell, _| shell.ide().update(|ide| ide.add_terminal_thread(machine, dir))).ok().map(|thread| listed(thread, false))
    }

    fn view(&self, id: &str, _: &mut Window, cx: &mut App) -> AnyElement {
        let shell = self
            .shells
            .borrow_mut()
            .entry(id.to_string())
            .or_insert_with(|| cx.new(|cx| ThreadShell::new(self.shell.clone(), self.machine.clone(), self.dir.clone(), id.to_string(), cx)))
            .clone();
        shell.into_any_element()
    }

    fn close(&self, id: &str, cx: &mut App) {
        self.shells.borrow_mut().remove(id);
        let _ = self.shell.update(cx, |shell, cx| {
            if let Err(error) = shell.ide().update(|ide| ide.close_terminal_thread(id)) {
                shell.show_error("Could not close the terminal", &format!("{error:#}"), cx);
            }
        });
    }
}

/// Where the shell of a terminal thread is.
enum ShellState {
    /// Not asked for yet.
    Idle,
    /// Asked for; it hasn't shown yet.
    Starting,
    Running,
    /// It ran, and its program ended (`exit`).
    Ended,
    /// It could not start, for this reason.
    Failed(String),
    /// The project whose terminals serve the chat is not loaded.
    NoProject,
}

/// The shell of a terminal thread, as its chat shows it: started when it doesn't run,
/// with a word while it starts, and a way to start another once it ended.
pub(super) struct ThreadShell {
    shell: WeakEntity<Shell>,
    machine: Option<String>,
    /// The chat's folder, where the shell starts.
    dir: String,
    /// The terminal thread whose shell it is.
    thread: String,
    /// The view of the workspace serving the chat, while it is loaded.
    workspace: Option<Entity<WorkspaceView>>,
    state: ShellState,
    /// Hears of the shell's workspace view as the window loads projects.
    _shell_changes: Option<Subscription>,
    /// Hears of the terminals of the workspace view as they start and end.
    _workspace_changes: Option<Subscription>,
}

impl ThreadShell {
    fn new(shell: WeakEntity<Shell>, machine: Option<String>, dir: String, thread: String, cx: &mut Context<Self>) -> Self {
        let shell_changes = shell.upgrade().map(|shell| cx.observe(&shell, |this, _, cx| this.refresh(cx)));
        let mut this =
            Self { shell, machine, dir, thread, workspace: None, state: ShellState::Idle, _shell_changes: shell_changes, _workspace_changes: None };
        this.refresh(cx);
        this
    }

    /// Follow the workspace serving the chat and its terminals: start the shell when
    /// it was not asked for, and see whether it runs.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let workspace = self.shell.upgrade().and_then(|shell| shell.read(cx).chat_workspace_view(self.machine.as_deref(), Path::new(&self.dir)));
        if workspace != self.workspace {
            self._workspace_changes = workspace.as_ref().map(|workspace| cx.observe(workspace, |this, _, cx| this.refresh(cx)));
            self.workspace = workspace;
        }
        let Some(workspace) = self.workspace.clone() else {
            self.state = ShellState::NoProject;
            cx.notify();
            return;
        };
        let runs = workspace.read(cx).chat_terminal(&self.thread).is_some();
        match (&self.state, runs) {
            (_, true) => self.state = ShellState::Running,
            (ShellState::Running, false) => self.state = ShellState::Ended,
            (ShellState::Idle | ShellState::NoProject, false) => self.start(&workspace, cx),
            (ShellState::Starting | ShellState::Ended | ShellState::Failed(_), false) => {}
        }
        cx.notify();
    }

    /// Ask `workspace` for the shell.
    fn start(&mut self, workspace: &Entity<WorkspaceView>, cx: &mut Context<Self>) {
        self.state = ShellState::Starting;
        let command = Command::OpenChatTerminal { thread: self.thread.clone(), cwd: self.dir.clone().into() };
        let pending = workspace.read(cx).model().send(command);
        cx.spawn(async move |this, cx| {
            if let Err(error) = pending.await {
                let _ = this.update(cx, |this, cx| {
                    this.state = ShellState::Failed(format!("{error:#}"));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Start a shell again, after the last ended or could not start.
    fn start_again(&mut self, cx: &mut Context<Self>) {
        self.state = ShellState::Idle;
        self.refresh(cx);
    }

    fn show_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (machine, dir) = (self.machine.clone(), self.dir.clone());
        let _ = self.shell.update(cx, |shell, cx| shell.show_chat_project(machine.as_deref(), Path::new(&dir), window, cx));
    }
}

impl Render for ThreadShell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let running = self.workspace.as_ref().and_then(|workspace| workspace.read(cx).chat_terminal(&self.thread));
        if let (ShellState::Running, Some(terminal)) = (&self.state, running) {
            return div().size_full().child(terminal);
        }
        let body = v_flex().size_full().items_center().justify_center().gap_2().px_4().text_sm().text_color(cx.theme().muted_foreground);
        let body = match &self.state {
            ShellState::Idle | ShellState::Starting | ShellState::Running => body.child("Starting a shell..."),
            ShellState::Ended => body
                .child("The shell ended.")
                .child(Button::new("start-shell").label("Start a new shell").small().primary().on_click(cx.listener(|this, _, _, cx| this.start_again(cx)))),
            ShellState::Failed(reason) => body
                .child(div().text_center().child(format!("The shell could not start: {reason}")))
                .child(Button::new("retry-shell").label("Try again").small().primary().on_click(cx.listener(|this, _, _, cx| this.start_again(cx)))),
            ShellState::NoProject => body
                .child("The shell runs in the project of this chat, which is not open.")
                .child(Button::new("open-project").label("Open the project").small().primary().on_click(cx.listener(|this, _, window, cx| this.show_project(window, cx)))),
        };
        div().size_full().child(body)
    }
}
