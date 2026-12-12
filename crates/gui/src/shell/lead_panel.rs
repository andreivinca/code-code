//! The Lead panel, left of the Projects panel: the one terminal where the agent
//! leading the work on a machine runs. It shows this machine's Lead, or the Lead of
//! the machine the Projects panel shows; the terminal runs on that machine.

use code_code_core::events::TerminalId;
use code_code_core::handle::WorkspaceHandle;
use code_code_core::plugin::remote::Connection;
use code_code_core::state::SharedState;
use code_code_core::workspace::{Command, Focus};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::resizable::{HandleEdge, resize_handle};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use crate::terminal::TerminalView;
use crate::ui::tabs;

const MIN_PANEL_WIDTH: Pixels = px(200.);
const MAX_PANEL_WIDTH: Pixels = px(1200.);

/// The Lead panel. Shared by every workspace view, which places it in its layout
/// while it is visible.
pub struct LeadPanel {
    /// The workspace of the Lead shown.
    model: WorkspaceHandle,
    /// The view of its terminal, while it has one.
    view: Option<(TerminalId, Entity<TerminalView>)>,
    state: SharedState,
    width: Pixels,
    /// The engine's focus request this panel acted on last.
    focus_serial: u64,
}

/// Dragged while resizing the panel.
struct ResizePanel;

impl Render for ResizePanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl LeadPanel {
    /// The panel of the Lead `model`, as wide as it was last time.
    pub(super) fn new(model: WorkspaceHandle, state: SharedState, cx: &mut Context<Self>) -> Self {
        let width = state.borrow().lead_width.map(px).unwrap_or(px(420.)).clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
        // The keyboard stays where the window puts it at start; later requests move it here.
        let (_, focus_serial) = model.read().focus_request();
        let mut this = Self { model, view: None, state, width, focus_serial };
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
        !self.state.borrow().lead_hidden
    }

    /// Show the panel, or hide it; saved with the next state write.
    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        let mut state = self.state.borrow_mut();
        state.lead_hidden = !state.lead_hidden;
        cx.notify();
    }

    /// Bring the panel in line with its workspace after it changed: the view of its
    /// terminal, and the keyboard where the engine asked.
    pub fn reconcile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_view(cx);
        let (focus, serial) = self.model.read().focus_request();
        if serial != self.focus_serial {
            self.focus_serial = serial;
            if let (Focus::Terminal(id), Some((shown, view))) = (focus, &self.view) {
                if id == *shown {
                    let handle = view.read(cx).focus_handle(cx);
                    handle.focus(window, cx);
                }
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

    fn render_header(&self, cx: &App) -> Div {
        let theme = cx.theme();
        let machine = self.model.location().unwrap_or_else(|| "This Machine".to_string());
        h_flex()
            .h(tabs::STRIP_HEIGHT)
            .flex_none()
            .px_4()
            .gap_2()
            .border_b_1()
            .border_color(theme.border)
            .text_sm()
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Lead"))
            .child(div().flex_1().min_w_0().truncate().text_xs().text_color(theme.muted_foreground).child(machine))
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
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<ResizePanel>, _, cx| {
                this.width = (e.event.position.x - e.bounds.left()).clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
                this.state.borrow_mut().lead_width = Some(f32::from(this.width));
                cx.notify();
            }))
            .child(self.render_header(cx))
            .child(div().flex_1().min_h_0().child(body))
            .child(
                resize_handle::<ResizePanel, ResizePanel>("lead-resize", Axis::Horizontal)
                    .inside(HandleEdge::Trailing)
                    .on_drag(ResizePanel, |_, _, _, cx| cx.new(|_| ResizePanel)),
            )
    }
}
