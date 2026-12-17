//! The Chat panel, right of the Projects panel: a project's chat with coding agents,
//! agent-chat's view (taken from Agentloft). The agents run in agent-chat's host on
//! the machine the project is on, in its folder; the view is that host's client
//! here, so what is typed stays here and only messages and events cross to another
//! machine. The button on a project's row shows its chat; the engine remembers which.

use std::collections::HashMap;

use agent_chat_ui::project_threads::NewThreads;
use agent_chat_ui::store::ProjectGit;
use code_code_chat::bindings;
use code_code_chat::link::Opener;
use code_code_core::Ide;
use code_code_core::runtime::Model;
use code_code_core::state::{ChatProject, SharedState};
use gpui_kit::component::{IconName, v_flex};
use gpui_kit::*;

use super::Shell;
use super::agent_chat::{AgentChat, ChatOf};
use super::column::{self, ResizeDrag};
use crate::theme;
use crate::ui::buttons;

const MIN_PANEL_WIDTH: Pixels = px(320.);
const MAX_PANEL_WIDTH: Pixels = px(1200.);

/// The project whose chat the panel shows, as the shell reads it from the engine.
pub struct ShownChat {
    pub project: ChatProject,
    /// The folder the agents work in, on the project's machine.
    pub dir: String,
    /// Where the project is in the engine's list.
    pub index: usize,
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
    /// The branch of each project and how many files it changed, as its Changes panel
    /// read them last; its chat's Artifacts menu lists them.
    git: HashMap<ChatProject, Option<ProjectGit>>,
}


impl ChatPanel {
    /// The panel at the width it had last time, showing nothing yet.
    pub(super) fn new(shell: WeakEntity<Shell>, ide: Model<Ide>, opener: Opener, state: SharedState) -> Self {
        let width = state.borrow().chat_width.map(px).unwrap_or(px(460.)).clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
        Self { shell, ide, state, width, opener, chats: HashMap::new(), shown: None, git: HashMap::new() }
    }

    pub fn width(&self) -> Pixels {
        self.width
    }

    /// Whether the panel is shown: while it shows a project's chat.
    pub fn is_visible(&self) -> bool {
        self.shown.is_some()
    }

    /// Show the chat of `chat`, connecting to its machine's host the first time, open
    /// at `thread` when one is given, or hide the panel for `None`. The chats of
    /// projects no longer `listed` go.
    pub(super) fn show(&mut self, chat: Option<ShownChat>, thread: Option<String>, listed: &[ChatProject], window: &mut Window, cx: &mut Context<Self>) {
        self.chats.retain(|project, _| listed.contains(project));
        let before = std::mem::replace(&mut self.shown, chat.as_ref().map(|chat| chat.project.clone()));
        if let Some(ShownChat { project, dir, index }) = chat {
            self.open_chat(project.clone(), dir, window, cx);
            if before.as_ref() != Some(&project) {
                self.propose_new_threads(project, index, cx);
            }
        }
        if let (Some(thread), Some(shown)) = (thread, self.shown.as_ref().and_then(|shown| self.chats.get(shown))) {
            shown.open_thread(thread, cx);
        }
        cx.notify();
    }

    /// Have the chat of `project` make the user's new threads in the workspace its
    /// plugin proposes, read again each time its chat shows (a branch checked out since
    /// lets them move to a worktree). The plugins here know only this machine's projects:
    /// another machine's chat makes them in its folder.
    fn propose_new_threads(&self, project: ChatProject, index: usize, cx: &mut Context<Self>) {
        if project.machine.is_some() {
            return;
        }
        let proposing = bindings::person_thread(&self.ide, index);
        cx.spawn(async move |this, cx| {
            let proposed = match proposing {
                Ok(proposing) => proposing.await,
                Err(error) => Err(error),
            };
            let new = match proposed {
                Ok(made) => NewThreads::Bound { binding: made.binding, pinned: made.pinned },
                Err(error) => NewThreads::Refused(format!("{error:#}")),
            };
            let _ = this.update(cx, |panel, cx| {
                if let Some(chat) = panel.chats.get(&project) {
                    chat.set_new_threads(Some(new), cx);
                }
            });
        })
        .detach();
    }

    /// The chat of `project`, whose agents work in `dir`, connecting to its machine's
    /// host the first time.
    fn open_chat(&mut self, project: ChatProject, dir: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.chats.contains_key(&project) {
            let chat = AgentChat::open(&self.opener, self.shell.clone(), self.ide.clone(), ChatOf::Project(project.clone()), dir, window, cx);
            chat.set_git(self.git.get(&project).cloned().flatten(), cx);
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


    /// `project` is on the branch and has changed the files `git` tells (`None` outside
    /// git), as its Changes panel read them last: its chat lists them.
    pub(super) fn set_git(&mut self, project: ChatProject, git: Option<ProjectGit>, cx: &mut App) {
        if let Some(chat) = self.chats.get(&project) {
            chat.set_git(git.clone(), cx);
        }
        self.git.insert(project, git);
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
