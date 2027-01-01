//! The Lead panel, left of the Projects panel: the chat with the coding agents that
//! lead the work on a machine, in its home folder. It shows this machine's Lead, or
//! the Lead of the machine chosen last; the agents run in agent-chat's host on that
//! machine. The Projects panel handles machine navigation.

use std::collections::HashMap;

use code_code_chat::link::Opener;
use code_code_core::plugin::remote::Connection;
use code_code_core::Ide;
use code_code_core::runtime::Model;
use code_code_core::state::SharedState;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, v_flex};
use gpui_kit::*;

use super::agent_chat::{AgentChat, ChatOf};
use crate::shell::Shell;
use crate::shell::column::{self, ResizeDrag};
use crate::theme;

const MIN_PANEL_WIDTH: Pixels = px(200.);
const MAX_PANEL_WIDTH: Pixels = px(1200.);

/// The Lead panel. Shared by every workspace view, which places it in its layout
/// while it is visible.
pub struct LeadPanel {
    shell: WeakEntity<Shell>,
    /// The engine, which keeps the chats' active threads.
    ide: Model<Ide>,
    /// How the chats reach the host of each machine: through the engine.
    opener: Opener,
    /// The Lead shown.
    shown: ShownLead,
    /// The chat of each machine whose Lead showed since the window opened, by its
    /// name (`None` for this one), kept with its thread and what is typed in it.
    pub(in crate::shell) chats: HashMap<Option<String>, AgentChat>,
    state: SharedState,
    width: Pixels,
    focus: FocusHandle,
}

/// The Lead the panel shows, as the shell reads it from the engine.
#[derive(Clone, Default)]
pub struct ShownLead {
    /// Its machine; `None` for this one.
    pub machine: Option<String>,
    /// Whether that machine can be reached; `None` for this one.
    pub connection: Option<Connection>,
    /// The folder its agents work in, the home folder there, once known.
    pub dir: Option<String>,
}

impl LeadPanel {
    /// The panel, as wide as it was last time and showing nothing until the shell says
    /// which Lead, whose chats reach their hosts with `opener`.
    pub(in crate::shell) fn new(shell: WeakEntity<Shell>, ide: Model<Ide>, opener: Opener, state: SharedState, cx: &mut App) -> Self {
        let width = state.borrow().window.lead_width.map(px).unwrap_or(px(420.)).clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
        Self { shell, ide, opener, shown: ShownLead::default(), chats: HashMap::new(), state, width, focus: cx.focus_handle() }
    }

    /// Show the Lead `shown`, opening its chat once its machine can be reached. The
    /// chats of machines no longer among `machines` go.
    pub(in crate::shell) fn show(&mut self, shown: ShownLead, machines: &[String], window: &mut Window, cx: &mut Context<Self>) {
        self.chats.retain(|machine, _| machine.as_ref().is_none_or(|machine| machines.contains(machine)));
        if let (true, Some(dir)) = (Self::is_reached(&shown), &shown.dir)
            && !self.chats.contains_key(&shown.machine)
        {
            let chat = AgentChat::open(&self.opener, self.shell.clone(), self.ide.clone(), ChatOf::Lead(shown.machine.clone()), dir.clone(), window, cx);
            self.chats.insert(shown.machine.clone(), chat);
        }
        self.shown = shown;
        cx.notify();
    }

    /// Whether the machine of the Lead `shown` can be reached: this one always.
    fn is_reached(shown: &ShownLead) -> bool {
        matches!(shown.connection, None | Some(Connection::Online))
    }

    pub fn width(&self) -> Pixels {
        self.width
    }

    /// Make it as wide as `width`, within its limits; saved with the next state write
    /// (switching projects, opening files, closing).
    pub fn set_width(&mut self, width: Pixels, cx: &mut Context<Self>) {
        self.width = width.clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
        self.state.borrow_mut().window.lead_width = Some(f32::from(self.width));
        cx.notify();
    }

    /// Whether the panel is shown.
    pub fn is_visible(&self) -> bool {
        self.state.borrow().window.lead_panel_visible()
    }

    /// Show the panel, or hide it; saved with the next state write.
    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        self.state.borrow_mut().window.toggle_lead_panel();
        cx.notify();
    }

    /// The chat of the Lead shown, while its machine can be reached.
    fn shown_chat(&self) -> Option<&AgentChat> {
        Self::is_reached(&self.shown).then(|| self.chats.get(&self.shown.machine)).flatten()
    }

    /// Give the keyboard to the message being written to the Lead.
    pub fn focus_message(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(chat) = self.shown_chat() {
            chat.focus_message(window, cx);
        }
    }

    /// Connect to the Lead's machine again, after the connection ended.
    fn reconnect(&self, window: &mut Window, cx: &mut Context<Self>) {
        let (shell, machine) = (self.shell.clone(), self.shown.machine.clone());
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| shell.connect_machine(machine.as_deref(), window, cx));
        });
    }

    /// What shows while there is no chat to show: the Lead's machine being reached, or
    /// out of reach, with a way to connect again; or its home folder unknown.
    fn render_without_chat(&self, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let body = v_flex().size_full().items_center().justify_center().gap_2().px_4().text_sm().text_color(muted);
        let machine = self.shown.machine.as_deref().unwrap_or("this machine");
        match &self.shown.connection {
            Some(Connection::Offline(reason)) => body
                .child(div().text_center().child(format!("{machine} cannot be reached: {reason}")))
                .child(Button::new("reconnect-lead").label("Reconnect").small().primary().on_click(cx.listener(|this, _, window, cx| this.reconnect(window, cx)))),
            Some(Connection::Idle | Connection::Connecting) => body.child(format!("Connecting to {machine}...")),
            None | Some(Connection::Online) => body.child(format!("{machine} has no home folder for the Lead's agents to work in")),
        }
    }
}

impl Focusable for LeadPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for LeadPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let background: Hsla = rgb(theme::CHAT_BACKGROUND).into();
        let body = match self.shown_chat() {
            Some(chat) => chat.element().into_any_element(),
            None => self.render_without_chat(cx).into_any_element(),
        };
        v_flex()
            .id("lead-panel")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .bg(background)
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<ResizeDrag<Self>>, _, cx| this.set_width(column::dragged_width(e), cx)))
            .child(body)
    }
}
