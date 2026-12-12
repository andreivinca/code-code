//! The Lead panel, left of the Projects panel: the one terminal where the agent
//! leading the work on a machine runs. It shows this machine's Lead, or the Lead of
//! the machine chosen last; the terminal runs on that machine. Its header goes from
//! machine to machine, as a path that starts at this machine (`../buildbox` is a
//! machine buildbox, added by a machine added here), and adds machines.

use std::rc::Rc;

use code_code_core::events::TerminalId;
use code_code_core::handle::WorkspaceHandle;
use code_code_core::plugin::remote::{Connection, reached_through, through_all};
use code_code_core::state::SharedState;
use code_code_core::workspace::{Command, Focus};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _, v_flex};
use gpui_kit::*;

use super::Shell;
use super::column::{self, ResizeDrag};
use crate::terminal::TerminalView;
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
    /// The workspace of the Lead shown.
    model: WorkspaceHandle,
    /// The view of its terminal, while it has one.
    view: Option<(TerminalId, Entity<TerminalView>)>,
    state: SharedState,
    width: Pixels,
    /// The engine's focus request this panel acted on last.
    focus_serial: u64,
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
    /// The panel of the Lead `model`, as wide as it was last time, whose header adds
    /// machines with `remote_commands`.
    pub(super) fn new(
        shell: WeakEntity<Shell>,
        remote_commands: Rc<[RemoteCommand]>,
        model: WorkspaceHandle,
        state: SharedState,
        cx: &mut Context<Self>,
    ) -> Self {
        let width = state.borrow().lead_width.map(px).unwrap_or(px(420.)).clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
        // The keyboard stays where the window puts it at start; later requests move it here.
        let (_, focus_serial) = model.read().focus_request();
        let mut this = Self { shell, remote_commands, model, view: None, state, width, focus_serial };
        this.sync_view(cx);
        this
    }

    /// The workspace of the Lead shown.
    pub fn model(&self) -> &WorkspaceHandle {
        &self.model
    }

    /// Show the Lead `model` from now on, unless it is shown.
    pub fn show(&mut self, model: WorkspaceHandle, cx: &mut Context<Self>) {
        if model == self.model {
            return;
        }
        self.focus_serial = model.read().focus_request().1;
        self.model = model;
        self.view = None;
        self.sync_view(cx);
        cx.notify();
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

    /// Bring the panel in line with its workspace after it changed: the view of its
    /// terminal, and the keyboard where the engine asked.
    pub fn reconcile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_view(cx);
        let (focus, serial) = self.model.read().focus_request();
        if serial != self.focus_serial {
            self.focus_serial = serial;
            if let (Focus::Terminal(id), Some((shown, view))) = (focus, &self.view) && id == *shown {
                let handle = view.read(cx).focus_handle(cx);
                handle.focus(window, cx);
            }
        }
        cx.notify();
    }

    /// Terminal `id` has new output, or its process ended.
    pub fn terminal_changed(&mut self, id: TerminalId, cx: &mut Context<Self>) {
        if let Some((_, view)) = self.view.as_ref().filter(|(shown, _)| *shown == id) {
            view.update(cx, |_, cx| cx.notify());
        }
    }

    /// The view of the Lead's terminal, made when it is new; none while another
    /// machine's Lead cannot be reached.
    fn sync_view(&mut self, cx: &mut Context<Self>) {
        let terminals = self.model.read().terminal_tabs();
        let reached = matches!(self.connection(), None | Some(Connection::Online));
        let Some(tab) = terminals.active().filter(|_| reached) else {
            self.view = None;
            return;
        };
        if self.view.as_ref().is_some_and(|(id, _)| *id == tab.id) {
            return;
        }
        let weak = self.model.downgrade();
        let view = cx.new(|cx| TerminalView::new(weak, tab, cx));
        self.view = Some((tab.id, view));
    }

    /// Start the Lead's shell again, after it ended.
    fn start_shell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        drop(self.model.send(Command::NewTerminalTab));
        self.reconcile(window, cx);
    }

    /// Whether another machine's Lead can be reached; `None` for this machine's.
    fn connection(&self) -> Option<Connection> {
        match &self.model {
            WorkspaceHandle::Local { .. } => None,
            WorkspaceHandle::Remote(remote) => Some(remote.connection()),
        }
    }

    /// Connect to the other machine's Lead again, after the connection ended.
    fn reconnect(&mut self, cx: &mut Context<Self>) {
        if let WorkspaceHandle::Remote(remote) = &self.model {
            remote.connect();
        }
        cx.notify();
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
    /// is (a menu of the machines beside it, across the header) and the buttons that add machines.
    fn render_header(&self, cx: &App) -> Div {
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
            .children(self.remote_commands.iter().enumerate().map(|(ix, remote)| {
                let (shell, kind) = (self.shell.clone(), remote.kind);
                buttons::icon_button(("add-machine", ix), IconName::Plus, remote.label).on_click(move |_, window, cx| {
                    let _ = shell.update(cx, |s, cx| s.start_remote_flow(kind, window, cx));
                })
            }))
    }

    /// What shows while there is no terminal to show: the Lead's machine being
    /// reached, or out of reach, with a way to connect again; or the Lead's shell
    /// ended, with a way to start it again.
    fn render_without_terminal(&self, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let body = v_flex().size_full().items_center().justify_center().gap_2().px_4().text_sm().text_color(muted);
        match self.connection() {
            None | Some(Connection::Online) => body.child("The Lead's shell has ended").child(
                Button::new("start-lead-shell").label("Start Shell").small().primary().on_click(cx.listener(|this, _, window, cx| this.start_shell(window, cx))),
            ),
            Some(Connection::Offline(_)) => body
                .child(div().text_center().child(self.model.read().status().to_string()))
                .child(Button::new("reconnect-lead").label("Reconnect").small().primary().on_click(cx.listener(|this, _, _, cx| this.reconnect(cx)))),
            Some(Connection::Idle | Connection::Connecting) => body.child(self.model.read().status().to_string()),
        }
    }
}

impl Render for LeadPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let background = cx.theme().background;
        let body = match &self.view {
            Some((_, view)) => view.clone().into_any_element(),
            None => self.render_without_terminal(cx).into_any_element(),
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
