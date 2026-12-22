//! What a client watches without attaching a workspace: one terminal's screen, and the
//! places explicit jumps lead to.

use std::path::Path;
use std::rc::Rc;

use code_code_core::events::{TerminalId, WorkspaceId};
use code_code_core::ide::ThreadBinding;
use code_code_core::runtime::{LocalFuture, Model, WeakModel};
use code_code_core::terminal::{TerminalScreen, TerminalSize};
use code_code_core::workspace::{Command, Navigate, Pending, Reply, TerminalAction, Workspace, terminal_tab_id};
use code_code_remote_protocol::screen::ScreenDelta;
use code_code_remote_protocol::{self as protocol, Response, ServerMessage};
use serde_json::Value;
use smol::channel::Sender;

use super::super::attached::project_closed;
use super::Session;

/// The binding of the thread a watch names, once looked up; `None` for the project's
/// own workspace.
type FindingBinding = LocalFuture<anyhow::Result<Option<ThreadBinding>>>;

/// A terminal the client watches, and what it last had of its screen.
pub(super) struct WatchedTerminal {
    workspace: WeakModel<Workspace>,
    id: WorkspaceId,
    terminal: TerminalId,
    sent: TerminalScreen,
    size: Option<TerminalSize>,
    dirty: bool,
}

impl Session {
    /// The client watches the jumps in the project at `path`, or in the workspace of
    /// `thread`, from now on, once the place is found.
    pub(super) fn begin_navigation_watch(&mut self, watch: u64, path: &Path, thread: Option<(String, u64)>) -> FindingBinding {
        self.navigation = Some((watch, None));
        self.binding_if_any(path, thread)
    }

    /// Follow the jumps for watch `watch`, unless it ended while its workspace was looked up.
    pub(super) fn watch_navigation(&mut self, watch: u64, path: &Path, found: anyhow::Result<Option<ThreadBinding>>) -> anyhow::Result<Response> {
        anyhow::ensure!(matches!(self.navigation, Some((now, _)) if now == watch), "Watch cancelled");
        let workspace = self.watched_workspace(path, found?)?;
        let out = self.out.clone();
        let navigate: Rc<Navigate> = Rc::new(move |path, line, column| {
            let message = ServerMessage::Navigate { watch, path: path.to_owned(), line, column };
            if let Ok(value) = protocol::encode(&message) {
                let _ = out.try_send(value);
            }
        });
        workspace.update(|w| w.follow_navigation(self.frontend, &navigate));
        self.navigation = Some((watch, Some(navigate)));
        Ok(Response::Reply(Reply::Done))
    }

    pub(super) fn unwatch_navigation(&mut self, watch: u64) {
        if self.navigation.as_ref().is_some_and(|(id, _)| *id == watch) {
            self.navigation = None;
        }
    }

    /// The client watches a terminal of the project at `path`, or of the workspace of
    /// `thread`, from now on, once the place is found.
    pub(super) fn begin_terminal_watch(&mut self, watch: u64, path: &Path, thread: Option<(String, u64)>) -> anyhow::Result<FindingBinding> {
        anyhow::ensure!(!self.terminals.contains_key(&watch), "Already watching this terminal");
        self.terminals.insert(watch, None);
        Ok(self.binding_if_any(path, thread))
    }

    /// Follow terminal tab `tab` for watch `watch`, unless it ended while its workspace
    /// was looked up.
    pub(super) fn watch_terminal(&mut self, watch: u64, path: &Path, found: anyhow::Result<Option<ThreadBinding>>, tab: &str) -> anyhow::Result<Response> {
        anyhow::ensure!(self.terminals.remove(&watch).is_some(), "Watch cancelled");
        let model = self.watched_workspace(path, found?)?;
        let workspace = model.read();
        let terminal = workspace.terminals().iter().find(|t| terminal_tab_id(t.id()) == tab).ok_or_else(|| anyhow::anyhow!("The terminal closed"))?;
        let watched = WatchedTerminal {
            workspace: model.downgrade(),
            id: workspace.id(),
            terminal: terminal.id(),
            sent: TerminalScreen::default(),
            size: None,
            dirty: true,
        };
        self.terminals.insert(watch, Some(watched));
        Ok(Response::Reply(Reply::Done))
    }

    /// Do `action` in the terminal of watch `watch`.
    pub(super) fn terminal_input(&self, watch: u64, action: TerminalAction) -> anyhow::Result<Pending> {
        let view = self.terminals.get(&watch).and_then(Option::as_ref).ok_or_else(|| anyhow::anyhow!("The terminal closed"))?;
        let workspace = view.workspace.upgrade().ok_or_else(project_closed)?;
        Ok(workspace.update(|w| w.apply(self.frontend, Command::Terminal { id: view.terminal, action })))
    }

    /// The binding of `thread`, a thread's id and the revision of where it works.
    fn binding_if_any(&self, path: &Path, thread: Option<(String, u64)>) -> FindingBinding {
        match thread {
            Some((thread, revision)) => {
                let found = self.binding_of(path, thread, revision);
                Box::pin(async move { found.await.map(Some) })
            }
            None => Box::pin(std::future::ready(Ok(None))),
        }
    }

    fn watched_workspace(&self, path: &Path, binding: Option<ThreadBinding>) -> anyhow::Result<Model<Workspace>> {
        let ide = self.ide()?;
        let ix = self.project_index(&ide, path)?;
        ide.update(|ide| match binding {
            Some(binding) => ide.thread_workspace(ix, &binding),
            None => ide.loaded_workspace(ix),
        })
    }

    /// Have the watched terminals of `workspace` sent again, or only `terminal` when
    /// given; whether any is watched.
    pub(super) fn mark_watches(&mut self, workspace: WorkspaceId, terminal: Option<TerminalId>) -> bool {
        let mut marked = false;
        for view in self.terminals.values_mut().flatten().filter(|view| view.id == workspace) {
            if terminal.is_none_or(|terminal| terminal == view.terminal) {
                view.dirty = true;
                marked = true;
            }
        }
        marked
    }

    /// End the watches of terminals of workspaces that are not among the `loaded` ones.
    pub(super) fn drop_closed_watches(&mut self, loaded: &[WorkspaceId]) {
        self.terminals.retain(|watch, view| {
            let closed = view.as_ref().is_some_and(|view| !loaded.contains(&view.id));
            if closed {
                end_watch(&self.out, *watch);
            }
            !closed
        });
    }

    /// Send what changed in the watched terminals.
    pub(super) fn flush_terminals(&mut self) {
        self.terminals.retain(|watch, slot| {
            let Some(view) = slot else {
                return true;
            };
            if !std::mem::take(&mut view.dirty) {
                return true;
            }
            let now = view.workspace.upgrade().and_then(|w| {
                let w = w.read();
                let terminal = w.terminal(view.terminal)?;
                Some((terminal.size(), terminal.screen()))
            });
            let frame = if let Some((size, screen)) = now {
                if view.size == Some(size) && screen == view.sent {
                    return true;
                }
                let delta = ScreenDelta::between(&view.sent, &screen);
                view.sent = screen;
                view.size = Some(size);
                Some((size, delta))
            } else {
                None
            };
            let open = frame.is_some();
            let message = ServerMessage::TerminalFrame { watch: *watch, frame };
            if let Ok(value) = protocol::encode(&message) {
                return self.out.try_send(value).is_ok() && open;
            }
            end_watch(&self.out, *watch);
            false
        });
    }
}

/// Tell the client that watch `watch` of a terminal ended.
fn end_watch(out: &Sender<Value>, watch: u64) {
    if let Ok(value) = protocol::encode(&ServerMessage::TerminalFrame { watch, frame: None }) {
        let _ = out.try_send(value);
    }
}
