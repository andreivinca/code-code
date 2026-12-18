//! The Chat panel, right of the Projects panel: a project's chat with coding agents,
//! agent-chat's view (taken from Agentloft). The agents run in agent-chat's host on
//! the machine the project is on, in its folder; the view is that host's client
//! here, so what is typed stays here and only messages and events cross to another
//! machine. The button on a project's row shows its chat; the engine remembers which.
//! The window's title bar shows the thread switch of the chat of the project shown,
//! whether the panel shows or not.

use std::collections::HashMap;
use std::rc::Rc;

use agent_chat_ui::project_threads::CreationState;
use agent_chat_ui::store::ProjectGit;
use code_code_chat::bindings::{self, Proposal};
use code_code_chat::link::Opener;
use code_code_core::Ide;
use code_code_core::events::WorkspaceId;
use code_code_core::runtime::Model;
use code_code_core::state::{ChatProject, SharedState};
use agent_chat_ui::chat::Reveal;
use gpui_kit::component::button::Button;
use gpui_kit::component::{IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::*;
use loft_protocol::ThreadId;

use super::Shell;
use super::agent_chat::{AgentChat, ChatOf};
use super::column::{self, ResizeDrag};
use crate::theme;
use crate::ui::buttons;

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
    /// The workspace it shows: its original, or the one of the thread its chat shows.
    pub workspace: Option<WorkspaceId>,
}

/// What a chat asked to show from the title bar while it was not open yet does once
/// it shows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum WhenShown {
    /// Start a new thread, once it knows how to make it.
    NewThread,
    /// Show its list of threads.
    Threads,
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
    chats: HashMap<ChatProject, AgentChat>,
    /// The project whose chat shows; `None` while the panel is hidden.
    shown: Option<ChatProject>,
    /// The project shown, whose chat's switch the title bar shows; `None` with no project
    /// shown.
    active: Option<ChatProject>,
    /// The project whose chat does what was asked of it while it was hidden and not
    /// open yet, once it shows.
    when_shown: Option<(ChatProject, WhenShown)>,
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
        Self { shell, ide, state, width, opener, chats: HashMap::new(), shown: None, active: None, when_shown: None, git: HashMap::new(), shown_workspace: None }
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
    /// panel, the title bar still naming the thread of `active`'s chat. The chats of
    /// projects no longer `listed` go.
    pub(super) fn show(&mut self, active: Option<ShownChat>, visible: bool, thread: Option<String>, listed: &[ChatProject], window: &mut Window, cx: &mut Context<Self>) {
        self.chats.retain(|project, _| listed.contains(project));
        let was_active = std::mem::replace(&mut self.active, active.as_ref().map(|chat| chat.project.clone()));
        if self.active != was_active {
            self.ask_for_shown_thread(window, cx);
        }
        self.shown_workspace = active.as_ref().and_then(|chat| chat.workspace);
        let chat = active.filter(|_| visible);
        let before = std::mem::replace(&mut self.shown, chat.as_ref().map(|chat| chat.project.clone()));
        if let Some(ShownChat { project, kind, dir, index, .. }) = chat {
            self.open_chat(project.clone(), kind, dir, window, cx);
            if before.as_ref() != Some(&project) {
                self.propose_new_threads(project.clone(), index, cx);
            }
            match self.when_shown.take_if(|(waiting, _)| *waiting == project) {
                Some((_, WhenShown::Threads)) => self.chats[&project].show_threads(cx),
                Some((_, WhenShown::NewThread)) => self.chats[&project].start_new_thread(cx),
                None => {}
            }
        }
        if let (Some(thread), Some(shown)) = (thread, self.shown.as_ref().and_then(|shown| self.chats.get(shown))) {
            shown.open_thread(thread, cx);
        }
        self.show_git(cx);
        cx.notify();
    }

    /// Have the chat of the project shown, now that it shows, ask the window to show the
    /// project with the workspace of the thread it shows, as it does each time it shows
    /// another. Done once the panel's update is over, since showing a project updates
    /// the panels.
    fn ask_for_shown_thread(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.active.clone() else {
            return;
        };
        let Some((shown, store)) = self.chats.get(&project).and_then(|chat| chat.shown_request(cx)) else {
            return;
        };
        let shell = self.shell.clone();
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| shell.select_chat_thread(project, shown, store, window, cx));
        });
    }

    /// Have the chat of the project shown list the branch and changed files of the
    /// workspace the project shows, as read last.
    fn show_git(&self, cx: &mut App) {
        let (Some(chat), Some(workspace)) = (self.active.as_ref().and_then(|active| self.chats.get(active)), self.shown_workspace) else {
            return;
        };
        chat.set_git(self.git.get(&workspace).cloned().flatten(), cx);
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

    /// Have the chat of `project` do `then` once it shows.
    pub(super) fn when_shown(&mut self, project: ChatProject, then: WhenShown) {
        self.when_shown = Some((project, then));
    }

    /// The chat of `project`, of `kind`, whose agents work in `dir`, connecting to its
    /// machine's host the first time.
    fn open_chat(&mut self, project: ChatProject, kind: String, dir: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.chats.contains_key(&project) {
            let of = ChatOf::Project { project: project.clone(), kind };
            let mut chat = AgentChat::open(&self.opener, self.shell.clone(), self.ide.clone(), of, dir, window, cx);
            chat.move_switch_to_title_bar(self.reveal(&project), cx);
            let close_shell = self.shell.clone();
            chat.set_header_end(cx, move |cx| {
                let close_shell = close_shell.clone();
                buttons::icon_button("chat-close", IconName::Close, "Hide Chat", cx)
                    .on_click(move |_, _, cx| {
                        let _ = close_shell.update(cx, |shell, cx| shell.show_chat(None, cx));
                    })
                    .into_any_element()
            });
            self.chats.insert(project, chat);
        }
    }


    /// What shows the chat of `project` when a button of its switch in the title bar
    /// needs it to, once the chat's update is over, since showing it updates the panel.
    fn reveal(&self, project: &ChatProject) -> Reveal {
        let (shell, project) = (self.shell.clone(), project.clone());
        Rc::new(move |window, cx| {
            let (shell, project) = (shell.clone(), project.clone());
            window.defer(cx, move |_, cx| {
                let _ = shell.update(cx, |shell, cx| shell.reveal_chat(&project, cx));
            });
        })
    }

    /// What the title bar shows of the chat of the project shown: its thread switch;
    /// while the chat was never opened, buttons that open it, on a new thread or on its
    /// list. `None` with no project shown.
    pub fn title_switch(&self, cx: &App) -> Option<AnyElement> {
        let project = self.active.clone()?;
        if let Some(chat) = self.chats.get(&project) {
            return chat.title_switch().map(IntoElement::into_any_element);
        }
        let opens = |then: WhenShown| {
            let (shell, project) = (self.shell.clone(), project.clone());
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                let _ = shell.update(cx, |shell, cx| shell.open_chat_then(&project, then, cx));
            }
        };
        let new_thread = buttons::icon_button("closed-chat-new-thread", IconName::Plus, "New thread", cx).on_click(opens(WhenShown::NewThread));
        let threads = buttons::ghost_button(Button::new("closed-chat-threads"), cx).label("Threads").small().on_click(opens(WhenShown::Threads));
        Some(h_flex().gap_2().items_center().child(new_thread).child(threads).into_any_element())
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

    /// Start a new thread in the chat of `project`, when it is open; say whether it is.
    pub(super) fn start_new_thread(&self, project: &ChatProject, cx: &mut App) -> bool {
        let Some(chat) = self.chats.get(project) else {
            return false;
        };
        chat.start_new_thread(cx);
        true
    }

    /// Have the chat of `project`, if open, leave a thread working elsewhere than in the
    /// project's original workspace for its list.
    pub(super) fn leave_own_workspace(&self, project: &ChatProject, cx: &mut App) {
        if let Some(chat) = self.chats.get(project) {
            chat.leave_own_workspace(cx);
        }
    }

    /// Whether the chat of `project` shows its thread `thread`.
    pub(super) fn shows_thread(&self, project: &ChatProject, thread: &ThreadId, cx: &App) -> bool {
        self.chats.get(project).and_then(|chat| chat.shown_thread(cx)).as_ref() == Some(thread)
    }

    /// Open the chat of `chat`'s project at `thread`, which the project showed last with
    /// its workspace, even while the panel is hidden: the project shows that workspace
    /// again as the chat asks for it.
    pub(super) fn restore(&mut self, chat: ShownChat, thread: String, window: &mut Window, cx: &mut Context<Self>) {
        let ShownChat { project, kind, dir, .. } = chat;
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
    }
}
