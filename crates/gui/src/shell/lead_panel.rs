//! The Lead panel, left of the Projects panel: the chat with the coding agents that
//! lead the work on a machine, in its home folder. It shows this machine's Lead, or
//! the Lead of the machine chosen last; the agents run in agent-chat's host on that
//! machine. Its header goes from machine to machine, as a path that starts at this
//! machine (`../buildbox` is a machine buildbox, added by a machine added here), and
//! adds machines.

use std::collections::HashMap;
use std::rc::Rc;

use code_code_chat::link::Opener;
use code_code_core::plugin::remote::{Connection, reached_through, through_all};
use code_code_core::state::SharedState;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::Shell;
use super::agent_chat::AgentChat;
use super::column::{self, ResizeDrag};
use crate::ui::{buttons, panel_header};
use crate::workspace::RemoteCommand;

/// What the header calls this machine.
const THIS_MACHINE: &str = "This Machine";

const MIN_PANEL_WIDTH: Pixels = px(200.);
const MAX_PANEL_WIDTH: Pixels = px(1200.);

/// The Lead panel. Shared by every workspace view, which places it in its layout
/// while it is visible.
pub struct LeadPanel {
    shell: WeakEntity<Shell>,
    /// The remote plugins' entries that add a machine, each a button of the header.
    remote_commands: Rc<[RemoteCommand]>,
    /// How the chats reach the host of each machine: through the engine.
    opener: Opener,
    /// The Lead shown.
    shown: ShownLead,
    /// The chat of each machine whose Lead showed since the window opened, by its
    /// name (`None` for this one), kept with its thread and what is typed in it.
    chats: HashMap<Option<String>, AgentChat>,
    state: SharedState,
    width: Pixels,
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

/// The machine whose Lead shows, and where the header's menu goes instead.
struct LeadPlaces {
    /// The machine whose Lead shows; `None` for this one.
    lead: Option<String>,
    /// What people call it.
    label: String,
    /// The machines the menu goes to.
    places: Vec<Place>,
}

/// A machine the header's menu shows the Lead of.
#[derive(Clone)]
struct Place {
    /// Its name; `None` for this one.
    machine: Option<String>,
    /// What people call it.
    label: String,
}

impl LeadPanel {
    /// The panel, as wide as it was last time and showing nothing until the shell says
    /// which Lead, whose header adds machines with `remote_commands` and whose chats
    /// reach their hosts with `opener`.
    pub(super) fn new(shell: WeakEntity<Shell>, remote_commands: Rc<[RemoteCommand]>, opener: Opener, state: SharedState) -> Self {
        let width = state.borrow().lead_width.map(px).unwrap_or(px(420.)).clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
        Self { shell, remote_commands, opener, shown: ShownLead::default(), chats: HashMap::new(), state, width }
    }

    /// Show the Lead `shown`, opening its chat once its machine can be reached. The
    /// chats of machines no longer among `machines` go.
    pub(super) fn show(&mut self, shown: ShownLead, machines: &[String], window: &mut Window, cx: &mut Context<Self>) {
        self.chats.retain(|machine, _| machine.as_ref().is_none_or(|machine| machines.contains(machine)));
        if let (true, Some(dir)) = (Self::is_reached(&shown), &shown.dir)
            && !self.chats.contains_key(&shown.machine)
        {
            let chat = AgentChat::open(&self.opener, self.shell.clone(), shown.machine.clone(), dir.clone(), window, cx);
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

    /// Whether the panel is shown.
    pub fn is_visible(&self) -> bool {
        self.state.borrow().lead_panel_visible()
    }

    /// Show the panel, or hide it; saved with the next state write.
    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        self.state.borrow_mut().toggle_lead_panel();
        cx.notify();
    }

    /// The chat of the Lead shown, while its machine can be reached.
    fn shown_chat(&self) -> Option<&AgentChat> {
        Self::is_reached(&self.shown).then(|| self.chats.get(&self.shown.machine)).flatten()
    }

    /// Start a new thread in the Lead's chat.
    fn new_thread(&mut self, cx: &mut Context<Self>) {
        if let Some(chat) = self.shown_chat() {
            chat.new_thread(cx);
        }
    }

    /// Connect to the Lead's machine again, after the connection ended.
    fn reconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let machine = self.shown.machine.clone();
        let _ = self.shell.update(cx, |shell, cx| shell.connect_machine(machine.as_deref(), window, cx));
    }

    /// The machine whose Lead shows, with what people call it, and the machines the
    /// header's menu goes to instead: the one that added it (this one for a machine
    /// added here) and the machines that one added, each with its label.
    fn places(&self, cx: &App) -> LeadPlaces {
        let Some(shell) = self.shell.upgrade() else {
            return LeadPlaces { lead: None, label: THIS_MACHINE.to_string(), places: Vec::new() };
        };
        let ide = shell.read(cx).ide().read();
        let lead = ide.lead_machine().map(|machine| machine.name());
        let label_of = |name: Option<&str>| {
            name.and_then(|name| ide.machines().iter().find(|entry| entry.name() == name)).map_or_else(|| THIS_MACHINE.to_string(), |entry| entry.label())
        };
        let base = lead.as_deref().and_then(reached_through);
        let places = std::iter::once(Place { machine: base.map(str::to_string), label: label_of(base) })
            .chain(ide.machines().iter().filter(|entry| reached_through(&entry.name()) == base).map(|entry| Place { machine: Some(entry.name()), label: entry.label() }))
            .collect();
        let label = label_of(lead.as_deref());
        LeadPlaces { lead, label, places }
    }

    /// The way back to the machine that added the Lead's machine, where the Lead shown
    /// is (a menu of the machines beside it, across the header), a new thread of its
    /// chat and the buttons that add machines.
    fn render_header(&self, cx: &mut Context<Self>) -> Div {
        let LeadPlaces { lead, label, places } = self.places(cx);
        let path = match &lead {
            Some(name) => format!("{}/{label}", ".".repeat(through_all(name).count() + 1)),
            None => label,
        };
        let back = lead.as_deref().map(|name| {
            let (shell, up) = (self.shell.clone(), reached_through(name).map(str::to_string));
            buttons::icon_button("lead-back", IconName::ChevronLeft, "Back").rounded(px(14.)).on_click(move |_, window, cx| {
                let _ = shell.update(cx, |s, cx| s.show_lead(up.as_deref(), window, cx));
            })
        });
        let shell = self.shell.clone();
        let switch = buttons::filled_button(Button::new("lead-machine"), cx).label(path).small().w_full().dropdown_caret(true).dropdown_menu(move |mut menu, _, _| {
            for Place { machine, label } in places.iter().cloned() {
                let (shell, checked) = (shell.clone(), machine == lead);
                menu = menu.item(PopupMenuItem::new(label).checked(checked).on_click(move |_, window, cx| {
                    let _ = shell.update(cx, |s, cx| s.show_lead(machine.as_deref(), window, cx));
                }));
            }
            menu
        });
        panel_header::header(cx)
            .pl_1()
            .pr_1()
            .gap_1()
            .text_sm()
            .children(back)
            .child(div().flex_1().min_w_0().child(switch))
            .when(self.shown_chat().is_some(), |header| {
                header.child(buttons::icon_button("lead-new-thread", AssetIcon::MessageSquarePlus, "New Chat").on_click(cx.listener(|this, _, _, cx| this.new_thread(cx))))
            })
            .children(self.remote_commands.iter().enumerate().map(|(ix, remote)| {
                let (shell, kind) = (self.shell.clone(), remote.kind);
                buttons::icon_button(("add-machine", ix), IconName::Plus, remote.label).on_click(move |_, window, cx| {
                    let _ = shell.update(cx, |s, cx| s.start_remote_flow(kind, window, cx));
                })
            }))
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

impl Render for LeadPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let background = cx.theme().background;
        let body = match self.shown_chat() {
            Some(chat) => chat.view().clone().into_any_element(),
            None => self.render_without_chat(cx).into_any_element(),
        };
        v_flex()
            .id("lead-panel")
            .relative()
            .w(self.width)
            .h_full()
            .flex_none()
            .bg(background)
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<ResizeDrag<Self>>, _, cx| {
                this.width = column::dragged_width(e, MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
                this.state.borrow_mut().lead_width = Some(f32::from(this.width));
                cx.notify();
            }))
            .child(self.render_header(cx))
            .child(div().flex_1().min_h_0().child(body))
            .child(column::divider::<Self>("lead-resize"))
    }
}
