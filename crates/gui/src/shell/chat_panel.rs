//! The Chat panel, right of the Projects panel: a project's chat with coding agents,
//! agent-chat's view (taken from Agentloft). The agents run in agent-chat's host on
//! the machine the project is on, in its folder; the view is that host's client
//! here, so what is typed stays here and only messages and events cross to another
//! machine. The button on a project's row shows its chat; the engine remembers which.
//! The title bar can switch projects and threads even while the panel is hidden.

use std::collections::HashMap;

use agent_chat_ui::chat::ChatView;
use agent_chat_ui::project_threads::CreationState;
use agent_chat_ui::store::ProjectGit;
use code_code_chat::bindings::{self, Proposal};
use code_code_chat::link::Opener;
use code_code_core::Ide;
use code_code_core::ide::ChatSelection;
use code_code_core::events::WorkspaceId;
use code_code_core::runtime::Model;
use code_code_core::state::{ChatProject, SharedState};
use gpui_kit::component::v_flex;
use gpui_kit::*;
use loft_protocol::ThreadId;

use super::Shell;
use super::agent_chat::{AgentChat, ChatOf};
use super::column::{self, ResizeDrag};
use crate::theme;

const MIN_PANEL_WIDTH: Pixels = px(320.);
const MAX_PANEL_WIDTH: Pixels = px(1200.);

/// The project shown, whose chat the panel shows while it shows, as the shell reads it
/// from the engine.
pub struct ShownChat {
    pub project: ChatProject,
    /// The kind of project: its plugin's, or `folder`.
    pub kind: String,
    /// The folder the agents work in, on the project's machine.
    pub dir: String,
    /// Where the project is in the engine's list.
    pub index: usize,
}

struct NewThread {
    project: ChatProject,
    source: Option<(WeakEntity<ChatView>, ThreadId)>,
}

/// The Chat panel. Shared by every workspace view, which places it in its layout
/// while it shows a project's chat.
pub struct ChatPanel {
    shell: WeakEntity<Shell>,
    /// The engine, which keeps the chats' active threads.
    ide: Model<Ide>,
    state: SharedState,
    width: Pixels,
    /// How the chats reach the host of each machine: through the engine.
    opener: Opener,
    /// The chat of each project shown since the window opened, kept with its thread,
    /// what is typed in it and its connection.
    pub(super) chats: HashMap<ChatProject, AgentChat>,
    /// The project whose chat shows; `None` while the panel is hidden.
    shown: Option<ChatProject>,
    /// The active project, even when the chat is hidden.
    active: Option<ChatProject>,
    /// A new thread requested before its project chat was opened.
    new_when_shown: Option<NewThread>,
    /// Browsing files with Chat hidden leaves the title bar's destination alone.
    pub(super) last_project: Option<ChatProject>,
    /// The branch of each loaded workspace and how many files it changed, as its
    /// Changes panel read them last; the Artifacts menu of the chat whose project shows
    /// it lists them.
    git: HashMap<WorkspaceId, Option<ProjectGit>>,
    /// The workspace the project shown shows.
    shown_workspace: Option<WorkspaceId>,
}


impl ChatPanel {
    /// The panel at the width it had last time, showing nothing yet.
    pub(super) fn new(shell: WeakEntity<Shell>, ide: Model<Ide>, opener: Opener, state: SharedState) -> Self {
        let width = state.borrow().chat_width.map(px).unwrap_or(px(460.)).clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
        Self { shell, ide, state, width, opener, chats: HashMap::new(), shown: None, active: None, last_project: None, new_when_shown: None, git: HashMap::new(), shown_workspace: None }
    }

    pub fn width(&self) -> Pixels {
        self.width
    }

    /// Whether the panel is shown: while it shows a project's chat.
    pub fn is_visible(&self) -> bool {
        self.shown.is_some()
    }

    /// Show the chat of `active`, the project shown, when `visible`, connecting to its
    /// machine's host the first time, open at `thread` when one is given; else hide the
    /// panel while keeping the selection. The chats of
    /// projects no longer `listed` go.
    pub(super) fn show(&mut self, active: Option<ShownChat>, visible: bool, selection: Option<ChatSelection>, listed: &[ChatProject], window: &mut Window, cx: &mut Context<Self>) {
        self.chats.retain(|project, _| listed.contains(project));
        self.last_project.take_if(|project| !listed.contains(project));
        self.active = active.as_ref().map(|chat| chat.project.clone());
        let reveal = matches!(selection, Some(ChatSelection::Reveal(_) | ChatSelection::Open(_)));
        if visible || reveal || self.ide.read().selected_thread().is_some() {
            self.last_project = self.active.clone();
        }
        let chat = active.filter(|_| visible || reveal);
        let before = std::mem::replace(&mut self.shown, chat.as_ref().filter(|_| visible).map(|chat| chat.project.clone()));
        if before != self.shown && let Some(previous) = before.as_ref().and_then(|owner| self.chats.get(owner)) {
            previous.view.update(cx, |view, _| view.cancel_draft_move());
        }
        if let Some(ShownChat { project, kind, dir, index, .. }) = chat {
            self.open_chat(project.clone(), kind, dir, window, cx);
            if before.as_ref() != Some(&project) {
                if visible {
                    self.chats[&project].store.update(cx, |store, _| store.panel_shown());
                }
                self.propose_new_threads(project.clone(), index, cx);
            }
        }
        if let Some(chat) = self.active.as_ref().and_then(|active| self.chats.get(active)) {
            match selection {
                Some(ChatSelection::Open(id)) => chat.open_thread(id, cx),
                Some(ChatSelection::Resume(last)) => {
                    chat.store.update(cx, |store, cx| store.resume_project(last.map(ThreadId), cx));
                }
                Some(ChatSelection::Reveal(id)) => chat.reveal_presented(id, cx),
                Some(ChatSelection::Original) => chat.leave_own_workspace(cx),
                None => {}
            }
        }
        if let Some(new) = self.new_when_shown.take().filter(|new| Some(&new.project) == self.shown.as_ref()) {
            let chat = &self.chats[&new.project];
            match new.source {
                Some((source, id)) => chat.view.update(cx, |view, cx| view.start_new_from(source, id, cx)),
                None => chat.start_new_thread(cx),
            }
        }
        cx.notify();
    }

    /// A notice hides the previous checkout, including its branch and change count.
    pub(super) fn show_workspace(&mut self, workspace: Option<WorkspaceId>, cx: &mut App) {
        self.shown_workspace = workspace;
        self.show_git(cx);
    }

    /// Have the chat of the project shown list the branch and changed files of the
    /// workspace the project shows, as read last.
    fn show_git(&self, cx: &mut App) {
        if let Some(chat) = self.active.as_ref().and_then(|active| self.chats.get(active)) {
            let git = self.shown_workspace.and_then(|id| self.git.get(&id)).cloned().flatten();
            chat.set_git(git, cx);
        }
    }

    /// Forget what was read of workspaces no longer `loaded`.
    pub(super) fn keep_git_of(&mut self, loaded: &[WorkspaceId]) {
        self.git.retain(|id, _| loaded.contains(id));
    }

    /// Have the chat of `project` make the user's new threads in the workspace its
    /// plugin proposes, read again each time its chat shows (a branch checked out since
    /// lets them move to a worktree); a remote project's plugin is asked on its machine.
    /// A new thread asked for meanwhile waits for it.
    fn propose_new_threads(&self, project: ChatProject, index: usize, cx: &mut Context<Self>) {
        if let Some(chat) = self.chats.get(&project) {
            chat.set_creation(CreationState::Loading, cx);
        }
        let proposing = bindings::person_thread(&self.ide, index);
        cx.spawn(async move |this, cx| {
            let proposed = match proposing {
                Ok(proposing) => proposing.await,
                Err(error) => Err(error),
            };
            let new = match proposed {
                Ok(Proposal::Made(made)) => CreationState::Ready { binding: made.binding, pinned: made.pinned },
                Ok(Proposal::Asks(_)) => CreationState::Asks,
                Err(error) => CreationState::Refused(format!("{error:#}")),
            };
            let _ = this.update(cx, |panel, cx| {
                let Some(chat) = panel.chats.get(&project) else {
                    return;
                };
                chat.set_creation(new, cx);
            });
        })
        .detach();
    }

    pub(super) fn new_when_shown(&mut self, project: ChatProject, source: Option<(WeakEntity<ChatView>, ThreadId)>) {
        self.new_when_shown = Some(NewThread { project, source });
    }

    /// The chat of `project`, of `kind`, whose agents work in `dir`, connecting to its
    /// machine's host the first time.
    fn open_chat(&mut self, project: ChatProject, kind: String, dir: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.chats.contains_key(&project) {
            let of = ChatOf::Project { project: project.clone(), kind };
            let chat = AgentChat::open(&self.opener, self.shell.clone(), self.ide.clone(), of, dir, window, cx);
            self.chats.insert(project, chat);
        }
    }


    /// The workspace `workspace` is on the branch and has changed the files `git` tells
    /// (`None` outside git), as its Changes panel read them last: the chat of the
    /// project shown lists them while that project shows it.
    pub(super) fn set_git(&mut self, workspace: WorkspaceId, git: Option<ProjectGit>, cx: &mut App) {
        self.git.insert(workspace, git);
        if self.shown_workspace == Some(workspace) {
            self.show_git(cx);
        }
    }

    /// Wait for project navigation to finish before starting a thread in a hidden chat.
    /// Otherwise the original workspace selection can cancel the creation request.
    pub(super) fn start_new_thread(&self, project: &ChatProject, cx: &mut App) -> bool {
        if self.shown.as_ref() != Some(project) {
            return false;
        }
        let Some(chat) = self.chats.get(project) else {
            return false;
        };
        chat.start_new_thread(cx);
        true
    }

    /// Whether the chat of `project` shows its thread `thread`.
    pub(super) fn shows_thread(&self, project: &ChatProject, thread: &ThreadId, cx: &App) -> bool {
        self.active.as_ref() == Some(project) && self.chats.get(project).and_then(|chat| chat.shown_thread(cx)).as_ref() == Some(thread)
    }

    /// Open the chat of `chat`'s project at `thread`, which the project showed last with
    /// its workspace, even while the panel is hidden: the project shows that workspace
    /// again as the chat asks for it.
    pub(super) fn restore(&mut self, chat: ShownChat, thread: String, window: &mut Window, cx: &mut Context<Self>) {
        let ShownChat { project, kind, dir, .. } = chat;
        self.last_project = Some(project.clone());
        self.open_chat(project.clone(), kind, dir, window, cx);
        self.chats[&project].open_thread(thread, cx);
        cx.notify();
    }

    /// Hide the panel when it shows a chat, else show the chat of the project shown;
    /// remembered.
    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        let _ = self.shell.update(cx, |shell, cx| shell.toggle_chat_panel(cx));
    }
}

impl Render for ChatPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let background: Hsla = rgb(theme::CHAT_BACKGROUND).into();
        let shown = self.shown.as_ref().and_then(|shown| self.chats.get(shown)).map(|shown| shown.element());
        v_flex()
            .id("chat-panel")
            .relative()
            .size_full()
            .bg(background)
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<ResizeDrag<Self>>, _, cx| {
                this.width = column::dragged_width(e, MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
                this.state.borrow_mut().chat_width = Some(f32::from(this.width));
                cx.notify();
            }))
            .children(shown.map(|view| div().flex_1().min_h_0().child(view)))
            .test_support()
    }
}
