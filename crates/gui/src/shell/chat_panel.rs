//! The Chat panel, right of the Projects panel: a project's chat with coding agents,
//! agent-chat's view (taken from Agentloft). The agents run in agent-chat's host on
//! the machine the project is on, in its folder; the view is that host's client
//! here, so what is typed stays here and only messages and events cross to another
//! machine. The button on a project's row shows its chat; the engine remembers which.

use std::collections::HashMap;
use std::path::Path;

use agent_chat_ui::chat::ChatView;
use agent_chat_ui::store::{AppStore, Open, StoreEvent};
use agent_chat_ui::windows;
use code_code_chat::link::Opener;
use code_code_chat::runtime;
use code_code_chat::threads::DEFAULT_AGENT;
use code_code_core::state::{ChatProject, SharedState};
use gpui_kit::component::{ActiveTheme as _, IconName, v_flex};
use gpui_kit::*;
use loft_protocol::HarnessId;

use super::Shell;
use super::column::{self, ResizeDrag};
use crate::ui::{buttons, panel_header};

const MIN_PANEL_WIDTH: Pixels = px(320.);
const MAX_PANEL_WIDTH: Pixels = px(1200.);

/// The project whose chat the panel shows, as the shell reads it from the engine.
pub struct ShownChat {
    pub project: ChatProject,
    pub name: String,
    /// The folder the agents work in, on the project's machine.
    pub dir: String,
}

/// The Chat panel. Shared by every workspace view, which places it in its layout
/// while it shows a project's chat.
pub struct ChatPanel {
    shell: WeakEntity<Shell>,
    state: SharedState,
    width: Pixels,
    /// How the chats reach the host of each machine: through the engine.
    opener: Opener,
    /// The chat of each project shown since the window opened, kept with its thread,
    /// what is typed in it and its connection.
    chats: HashMap<ChatProject, ProjectChat>,
    /// The project whose chat shows; `None` while the panel is hidden.
    shown: Option<ChatProject>,
}

/// A project's chat.
struct ProjectChat {
    name: SharedString,
    /// The folder the agents work in, on the project's machine.
    dir: String,
    store: Entity<AppStore>,
    view: Entity<ChatView>,
    _events: Subscription,
}

impl ChatPanel {
    /// The panel at the width it had last time, showing nothing yet.
    pub(super) fn new(shell: WeakEntity<Shell>, opener: Opener, state: SharedState) -> Self {
        let width = state.borrow().chat_width.map(px).unwrap_or(px(460.)).clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
        Self { shell, state, width, opener, chats: HashMap::new(), shown: None }
    }

    pub fn width(&self) -> Pixels {
        self.width
    }

    /// Whether the panel is shown: while it shows a project's chat.
    pub fn is_visible(&self) -> bool {
        self.shown.is_some()
    }

    /// Show the chat of `chat`, connecting to its machine's host the first time, or
    /// hide the panel for `None`. The chats of projects no longer `listed` go.
    pub(super) fn show(&mut self, chat: Option<ShownChat>, listed: &[ChatProject], window: &mut Window, cx: &mut Context<Self>) {
        self.chats.retain(|project, _| listed.contains(project));
        self.shown = chat.as_ref().map(|chat| chat.project.clone());
        if let Some(ShownChat { project, name, dir }) = chat {
            if !self.chats.contains_key(&project) {
                let chat = self.open(&project, name, dir, window, cx);
                self.chats.insert(project.clone(), chat);
            }
            if let Some(chat) = self.chats.get(&project) {
                windows::embed(window.window_handle(), &chat.store, cx);
            }
        }
        cx.notify();
    }

    /// The chat of `project`, on the thread of its folder `dir` that changed last.
    fn open(&self, project: &ChatProject, name: String, dir: String, window: &mut Window, cx: &mut Context<Self>) -> ProjectChat {
        let place = self.opener.place(project.machine.clone());
        let open = Open::Latest { dir: dir.clone(), harness: HarnessId(DEFAULT_AGENT.to_string()) };
        let store = cx.new(|cx| AppStore::new(runtime::handle(), place, open, cx));
        let view = cx.new(|cx| ChatView::new(store.clone(), window, cx));
        let events = cx.subscribe_in(&store, window, Self::on_store_event);
        ProjectChat { name: name.into(), dir, store, view, _events: events }
    }

    /// The chat asks for what the window does: a file it names opens in the project's editor.
    fn on_store_event(&mut self, store: &Entity<AppStore>, event: &StoreEvent, window: &mut Window, cx: &mut Context<Self>) {
        let StoreEvent::OpenFile { thread_id, rel_path } = event else {
            return;
        };
        let Some(cwd) = store.read(cx).thread_cwd(thread_id, cx) else {
            return;
        };
        let path = Path::new(&cwd).join(rel_path);
        let _ = self.shell.update(cx, |shell, cx| shell.open_chat_file(path, window, cx));
    }

    /// Start a new thread in the shown project's folder.
    fn new_thread(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = self.shown.as_ref().and_then(|shown| self.chats.get(shown)) else {
            return;
        };
        let open = Open::New { dir: chat.dir.clone(), harness: HarnessId(DEFAULT_AGENT.to_string()) };
        chat.store.update(cx, |store, cx| store.open_thread(open, cx));
    }

    /// Hide the panel when it shows a chat, else show the chat of the project shown;
    /// remembered.
    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        let _ = self.shell.update(cx, |shell, cx| shell.toggle_chat_panel(cx));
    }

    /// The header: the project's name, a new thread, and hiding the panel.
    fn render_header(&self, name: SharedString, cx: &mut Context<Self>) -> Div {
        let close_shell = self.shell.clone();
        panel_header::header(cx)
            .pl_3()
            .pr_1()
            .gap_1()
            .text_sm()
            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(name))
            .child(buttons::icon_button("chat-new-thread", IconName::Plus, "New Chat").on_click(cx.listener(|this, _, _, cx| this.new_thread(cx))))
            .child(buttons::icon_button("chat-close", IconName::Close, "Hide Chat").on_click(move |_, _, cx| {
                let _ = close_shell.update(cx, |shell, cx| shell.show_chat(None, cx));
            }))
    }
}

impl Render for ChatPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let background = cx.theme().background;
        let shown = self.shown.as_ref().and_then(|shown| self.chats.get(shown)).map(|chat| (chat.name.clone(), chat.view.clone()));
        let panel = v_flex()
            .id("chat-panel")
            .relative()
            .w(self.width)
            .h_full()
            .flex_none()
            .bg(background)
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<ResizeDrag<Self>>, _, cx| {
                this.width = column::dragged_width(e, MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
                this.state.borrow_mut().chat_width = Some(f32::from(this.width));
                cx.notify();
            }));
        let Some((name, view)) = shown else {
            return panel;
        };
        panel
            .child(self.render_header(name, cx))
            .child(div().flex_1().min_h_0().child(view))
            .child(column::divider::<Self>("chat-resize"))
    }
}
