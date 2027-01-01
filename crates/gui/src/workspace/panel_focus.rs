//! Going from panel to panel with the keyboard: Alt with a panel's letter goes to it,
//! showing it, and hides it when it has the keyboard already; Alt with H, J, K or L goes to
//! the panel beside, and with Shift too moves the panel's edge there. The terminal UI has
//! the same keys.

use std::fmt::Display;

use code_code_core::state::{Panel, RightPanelTab, Side};
use code_code_core::workspace::Command;
use gpui_kit::*;

use super::WorkspaceView;

/// Give the panel the keyboard, showing it, or hide it when it has the keyboard.
#[derive(Clone, Debug, PartialEq, gpui_kit::Action)]
#[action(namespace = code_code, no_json)]
pub struct GoToPanel(pub Panel);

/// Give the keyboard to the panel on this side of the one that has it.
#[derive(Clone, Debug, PartialEq, gpui_kit::Action)]
#[action(namespace = code_code, no_json)]
pub struct GoBeside(pub Side);

/// Resize the panel that has the keyboard, its edge moving to this side ([`Panel::edge`]).
#[derive(Clone, Debug, PartialEq, gpui_kit::Action)]
#[action(namespace = code_code, no_json)]
pub struct MoveEdge(pub Side);

/// How far a key moves an edge.
const EDGE_STEP: Pixels = px(32.);

/// What has the keyboard in the parts of a workspace's view while nothing inside them does,
/// and tells which of them the focus is in.
pub(super) struct PartsFocus {
    pub(super) editor: FocusHandle,
    pub(super) terminals: FocusHandle,
    pub(super) right: FocusHandle,
}

impl PartsFocus {
    pub(super) fn new(cx: &mut App) -> Self {
        Self { editor: cx.focus_handle(), terminals: cx.focus_handle(), right: cx.focus_handle() }
    }
}

/// Bind `key`, a letter or one with `shift-` before it, with Alt to `action`, whatever has
/// the keyboard. On macOS Option types characters, so it is Ctrl+Option there.
pub(super) fn alt_binding(key: impl Display, action: impl Action, cx: &App) -> KeyBinding {
    let keys = match cfg!(target_os = "macos") {
        true => format!("ctrl-alt-{key}"),
        false => format!("alt-{key}"),
    };
    KeyBinding::load(&keys, Box::new(action), None, false, None, cx).expect("a letter with Alt is a key")
}

pub(super) fn bind_keys(cx: &mut App) {
    let panels = Panel::ALL.map(|panel| alt_binding(panel.letter(), GoToPanel(panel), cx));
    let sides = Side::ALL.map(|side| alt_binding(side.letter(), GoBeside(side), cx));
    let edges = Side::ALL.map(|side| alt_binding(format!("shift-{}", side.letter()), MoveEdge(side), cx));
    cx.bind_keys(panels.into_iter().chain(sides).chain(edges));
}

impl WorkspaceView {
    pub(super) fn on_go_to_panel(&mut self, action: &GoToPanel, window: &mut Window, cx: &mut Context<Self>) {
        let panel = action.0;
        // A notice shows in place of the documents, the terminals and the right panel.
        if self.notice.is_some() && matches!(panel, Panel::Editor | Panel::Bottom | Panel::Right) {
            return;
        }
        self.leave_palette(cx);
        if !self.panels_shown().contains(&panel) {
            self.show_panel(panel, window, cx);
        } else if self.focused_panel(window, cx) == Some(panel) {
            self.hide_focused_panel(panel, window, cx);
        } else {
            self.focus_panel(panel, window, cx);
        }
    }

    pub(super) fn on_go_beside(&mut self, action: &GoBeside, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_palette(cx);
        let shown = self.panels_shown();
        let beside = match self.focused_panel(window, cx) {
            Some(focused) => focused.beside(action.0, &shown),
            None => shown.first().copied(),
        };
        if let Some(panel) = beside {
            self.focus_panel(panel, window, cx);
        }
    }

    pub(super) fn on_move_edge(&mut self, action: &MoveEdge, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_palette(cx);
        let side = action.0;
        let Some((before, after)) = self.focused_panel(window, cx).and_then(|focused| focused.edge(side, &self.panels_shown())) else {
            return;
        };
        // How much longer what is before the edge gets.
        let by = match side {
            Side::Left | Side::Up => -EDGE_STEP,
            Side::Right | Side::Down => EDGE_STEP,
        };
        match (before, after) {
            (_, Panel::Bottom) => self.resize_bottom_panel(-by, window, cx),
            (_, Panel::Right) => self.set_right_panel_width(self.right_panel_width() - by, cx),
            (Panel::Lead, _) => self.panels.lead.update(cx, |lead, cx| lead.set_width(lead.width() + by, cx)),
            (Panel::Projects, _) => self.panels.projects.update(cx, |projects, cx| projects.set_width(projects.width() + by, cx)),
            (Panel::Chat, _) => self.panels.chat.update(cx, |chat, cx| chat.set_width(chat.width() + by, cx)),
            (Panel::Editor | Panel::Bottom | Panel::Right, _) => {}
        }
    }

    /// Make the bottom panel `by` higher; saved with the next state write.
    fn resize_bottom_panel(&mut self, by: Pixels, window: &mut Window, cx: &mut Context<Self>) {
        const BOTTOM: usize = 1;
        let Some(height) = self.center.read(cx).sizes().get(BOTTOM).copied() else {
            return;
        };
        self.center.update(cx, |center, cx| center.resize_panel(BOTTOM, height + by, window, cx));
        let resized = self.center.read(cx).sizes()[BOTTOM];
        self.state.borrow_mut().window.bottom_panel_height = Some(f32::from(resized));
    }

    /// The panels that show, from left to right.
    fn panels_shown(&self) -> Vec<Panel> {
        let bottom = self.model.read().bottom_panel_visible();
        let shown = Panel::visible(&self.state.borrow().window, bottom);
        match self.notice {
            Some(_) => shown.into_iter().filter(|panel| matches!(panel, Panel::Lead | Panel::Projects | Panel::Chat)).collect(),
            None => shown,
        }
    }

    /// The panel the focus is in.
    pub fn focused_panel(&self, window: &Window, cx: &App) -> Option<Panel> {
        Panel::ALL.into_iter().find(|panel| self.panel_focus(*panel, cx).contains_focused(window, cx))
    }

    fn panel_focus(&self, panel: Panel, cx: &App) -> FocusHandle {
        match panel {
            Panel::Lead => self.panels.lead.focus_handle(cx),
            Panel::Projects => self.panels.projects.focus_handle(cx),
            Panel::Chat => self.panels.chat.focus_handle(cx),
            Panel::Editor => self.parts_focus.editor.clone(),
            Panel::Bottom => self.parts_focus.terminals.clone(),
            Panel::Right => self.parts_focus.right.clone(),
        }
    }

    /// Show `panel` and give it the keyboard.
    fn show_panel(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        if panel != Panel::Bottom {
            self.toggle_panel(panel, window, cx);
            return self.focus_panel(panel, window, cx);
        }
        self.show_editor_area(cx);
        // Opened, the bottom panel asks for the keyboard itself.
        let is_open = self.model.read().bottom_panel_visible();
        match is_open {
            true => self.focus_panel(panel, window, cx),
            false => self.toggle_panel(panel, window, cx),
        }
    }

    /// Hide `panel`, which has the keyboard, and give that to one that still shows.
    fn hide_focused_panel(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        let mut shown = self.panels_shown();
        let is_hidden = |other: &Panel| *other == panel || (panel == Panel::Editor && *other == Panel::Bottom);
        shown.retain(|other| !is_hidden(other));
        self.toggle_panel(panel, window, cx);
        match panel.after_hidden(&shown) {
            Some(next) => self.focus_panel(next, window, cx),
            None => self.focus.focus(window, cx),
        }
    }

    fn toggle_panel(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        match panel {
            Panel::Lead => self.toggle_lead(cx),
            Panel::Projects => self.toggle_projects(cx),
            Panel::Chat => self.toggle_chat(cx),
            Panel::Editor => self.toggle_editor_area(cx),
            Panel::Bottom => self.send(Command::ToggleTerminalPanel, window, cx),
            Panel::Right => self.toggle_right_panel(cx),
        }
    }

    /// Give the keyboard to what `panel` is used with: its list, its text or its search.
    fn focus_panel(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        self.panel_focus(panel, cx).focus(window, cx);
        match panel {
            Panel::Lead => self.panels.lead.update(cx, |lead, cx| lead.focus_message(window, cx)),
            Panel::Projects => self.panels.projects.update(cx, |projects, cx| projects.focus_list(window, cx)),
            Panel::Chat => self.panels.chat.update(cx, |chat, cx| chat.focus_message(window, cx)),
            Panel::Editor => {
                let active = self.model.read().docs().active().map(|document| document.id());
                if let Some(id) = active.filter(|_| self.shown_agent.is_none()) {
                    self.editors.focus(id, window, cx);
                }
            }
            Panel::Bottom => {
                let terminal = {
                    let workspace = self.model.read();
                    workspace.terminal_tabs().active().filter(|_| !workspace.debug_tab_shown()).map(|terminal| terminal.id)
                };
                if let Some(view) = terminal.and_then(|id| self.terminals.get(&id)) {
                    view.focus_handle(cx).focus(window, cx);
                }
            }
            Panel::Right => self.focus_right_tab(window, cx),
        }
    }

    /// Give the keyboard to the list, or the search, of what the right panel shows.
    fn focus_right_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shows_plugin_tree() {
            return self.plugin_tree.focus(window, cx);
        }
        match self.right_tab_shown(cx) {
            RightPanelTab::Explorer => self.explorer.state.update(cx, |tree, cx| tree.focus(window, cx)),
            RightPanelTab::Search => self.search.update(cx, |search, cx| search.focus(None, window, cx)),
            RightPanelTab::Changes => self.changes.update(cx, |changes, cx| changes.focus(window, cx)),
            RightPanelTab::Tests => self.tests.update(cx, |tests, cx| tests.focus(window, cx)),
        }
    }

    /// Show the tab `by` tabs further: of the right panel or of the terminals while the
    /// focus is there, else of the documents.
    pub(super) fn step_tab(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.focused_panel(window, cx);
        if focused == Some(Panel::Right) {
            self.show_right_tab(self.right_tab_beside(by, cx), window, cx);
            return self.focus_panel(Panel::Right, window, cx);
        }
        let terminals = focused == Some(Panel::Bottom);
        let (active, len) = {
            let workspace = self.model.read();
            match terminals {
                true => (workspace.terminal_tabs().active_index(), workspace.terminal_tabs().len()),
                false => (workspace.docs().active_index(), workspace.docs().len()),
            }
        };
        let Some(active) = active else {
            return;
        };
        let ix = (active as isize + by).rem_euclid(len as isize) as usize;
        let command = match terminals {
            true => Command::SelectTerminalTab { ix },
            false => Command::ActivateDocument { ix, focus: true },
        };
        self.send(command, window, cx);
    }
}
