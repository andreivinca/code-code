//! The panel of this machine's own terminals, left of the Projects panel. Its shells
//! run here, whichever project is shown, and stay when projects close; the bottom
//! panel's terminals run in the project shown (on its machine, for a remote one).

use std::collections::HashMap;

use code_code_core::events::TerminalId;
use code_code_core::handle::WorkspaceHandle;
use code_code_core::state::SharedState;
use code_code_core::workspace::{Command, Focus};
use gpui_kit::component::resizable::{HandleEdge, resize_handle};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::*;

use crate::terminal::TerminalView;
use crate::ui::tabs::{self, StripScroll, TabColors, TabKind, TabStrip};
use crate::ui::terminal_tabs;

const MIN_PANEL_WIDTH: Pixels = px(200.);
const MAX_PANEL_WIDTH: Pixels = px(1200.);

/// The local terminals: their tabs and the view of the one shown. Shared by every
/// workspace view, which places it in its layout while it is visible.
pub struct LocalTerminals {
    /// The engine's workspace of this machine's own terminals.
    model: WorkspaceHandle,
    /// The views of the terminals.
    views: HashMap<TerminalId, Entity<TerminalView>>,
    state: SharedState,
    width: Pixels,
    /// The engine's focus request this panel acted on last.
    focus_serial: u64,
    tabs_scroll: StripScroll<TerminalId>,
}

/// Dragged while resizing the panel.
struct ResizePanel;

impl Render for ResizePanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl LocalTerminals {
    /// The panel of `model`'s terminals, as wide and as visible as it was last time.
    pub(super) fn new(model: WorkspaceHandle, state: SharedState, cx: &mut Context<Self>) -> Self {
        let (width, hidden) = {
            let state = state.borrow();
            (state.local_terminals_width.map(px).unwrap_or(px(420.)).clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH), state.local_terminals_hidden)
        };
        drop(model.send(Command::SetBottomPanelVisible { visible: !hidden }));
        // The keyboard stays where the window puts it at start; later requests move it here.
        let (_, focus_serial) = model.read().focus_request();
        let mut this = Self { model, views: HashMap::new(), state, width, focus_serial, tabs_scroll: StripScroll::new() };
        this.sync_views(cx);
        this
    }

    /// The workspace of the local terminals.
    pub fn model(&self) -> &WorkspaceHandle {
        &self.model
    }

    pub fn width(&self) -> Pixels {
        self.width
    }

    /// Whether the panel is shown; agents can show and hide it too.
    pub fn is_visible(&self) -> bool {
        self.model.read().bottom_panel_visible()
    }

    /// Show the panel, with a shell if it has none, or hide it.
    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        drop(self.model.send(Command::ToggleTerminalPanel));
        self.reconcile(window, cx);
    }

    /// Bring the panel in line with its workspace after it changed: a view for each new
    /// terminal, the keyboard where the engine asked, and its visibility remembered.
    pub fn reconcile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_views(cx);
        let terminals = self.model.read().terminal_tabs();
        self.tabs_scroll.follow(terminals.active().map(|tab| tab.id).zip(terminals.active_index()));
        let (focus, serial) = self.model.read().focus_request();
        if serial != self.focus_serial {
            self.focus_serial = serial;
            if let Focus::Terminal(id) = focus {
                if let Some(view) = self.views.get(&id) {
                    let handle = view.read(cx).focus_handle(cx);
                    handle.focus(window, cx);
                }
            }
        }
        // Saved with the next state write, as the Projects panel's width is.
        self.state.borrow_mut().local_terminals_hidden = !self.is_visible();
        cx.notify();
    }

    /// Terminal `id` has new output, or its process ended.
    pub fn terminal_changed(&mut self, id: TerminalId, cx: &mut Context<Self>) {
        if let Some(view) = self.views.get(&id) {
            view.update(cx, |_, cx| cx.notify());
        }
    }

    fn sync_views(&mut self, cx: &mut Context<Self>) {
        let tabs = self.model.read().terminal_tabs();
        self.views.retain(|id, _| tabs.iter().any(|tab| tab.id == *id));
        for tab in tabs.iter() {
            if !self.views.contains_key(&tab.id) {
                let weak = self.model.downgrade();
                let view = cx.new(|cx| TerminalView::new(weak, tab, cx));
                self.views.insert(tab.id, view);
            }
        }
    }

    fn send(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        drop(self.model.send(command));
        self.reconcile(window, cx);
    }
}

impl Render for LocalTerminals {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let background = cx.theme().background;
        let colors = TabColors::new(cx);
        let strip = TabStrip { workspace: self.model.id(), kind: TabKind::Terminals };
        let terminals = self.model.read().terminal_tabs();
        let tabs: Vec<_> = terminals
            .iter()
            .enumerate()
            .map(|(ix, terminal)| {
                let active = Some(ix) == terminals.active_index();
                let select = cx.listener(move |this, _, window, cx| this.send(Command::SelectTerminalTab { ix }, window, cx));
                let weak = cx.weak_entity();
                let close = move |window: &mut Window, cx: &mut App| {
                    let _ = weak.update(cx, |this, cx| this.send(Command::CloseTerminal { ix }, window, cx));
                };
                let weak = cx.weak_entity();
                let move_tab = move |from: usize, to: usize, window: &mut Window, cx: &mut App| {
                    let _ = weak.update(cx, |this, cx| this.send(Command::MoveTerminal { from, to }, window, cx));
                };
                terminal_tabs::terminal_tab(ix, strip, terminal, active, colors, select, close, move_tab, cx)
            })
            .collect();
        let body = terminals.active().and_then(|terminal| self.views.get(&terminal.id)).cloned();
        v_flex()
            .id("local-terminals")
            .relative()
            .w(self.width)
            .h_full()
            .flex_none()
            .bg(background)
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<ResizePanel>, _, cx| {
                this.width = (e.event.position.x - e.bounds.left()).clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
                this.state.borrow_mut().local_terminals_width = Some(f32::from(this.width));
                cx.notify();
            }))
            .child(
                h_flex().h(tabs::STRIP_HEIGHT).flex_none().bg(colors.strip).child(
                    tabs::strip("local-terminal-tabs", strip).flex_1().min_w_0().track_scroll(self.tabs_scroll.handle()).children(tabs).child(terminal_tabs::new_terminal_button(
                        "new-local-terminal",
                        "New Local Terminal",
                        cx.listener(|this, _, window, cx| this.send(Command::NewTerminalTab, window, cx)),
                    )),
                ),
            )
            .child(div().flex_1().min_h_0().children(body))
            .child(
                resize_handle::<ResizePanel, ResizePanel>("local-terminals-resize", Axis::Horizontal)
                    .inside(HandleEdge::Trailing)
                    .on_drag(ResizePanel, |_, _, _, cx| cx.new(|_| ResizePanel)),
            )
    }
}
