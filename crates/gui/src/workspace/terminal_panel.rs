//! The terminal panel of a workspace: its tabs (shells, the build, the running
//! apps, the Debug tab while debugging, and the chats' subagents) and the view of the
//! one shown.

use code_code_core::workspace::Command;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use super::actions::{NewTerminal, ShowDebug};
use super::terminal_tabs::{self, TabHandlers};
use super::{TabKind, TabStrip, WorkspaceView};
use crate::ui::tabs::{self, TabColors};

impl WorkspaceView {
    pub(super) fn render_terminal_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, background) = (theme.muted_foreground, theme.background);
        let colors = TabColors::new(cx);
        let strip = TabStrip { workspace: self.model.id(), kind: TabKind::Terminals };
        let workspace = self.model.read();
        let debugging = workspace.is_debugging();
        let agent_shown = self.shown_agent.is_some();
        let debug_shown = workspace.debug_tab_shown() && !agent_shown;
        let view_shown = workspace.view_tab_shown() && !agent_shown;
        let debug_tab = debugging.then(|| {
            tabs::tab("debug-tab", "debug-tab".into(), debug_shown, colors)
                .child(Icon::new(gpui_kit::assets::IconName::Bug).xsmall().text_color(muted))
                .child("Debug")
                .tooltip(|window, cx| Tooltip::new("Debug").action(&ShowDebug, None).build(window, cx))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.leave_agent_tab(cx);
                    this.on_show_debug(&ShowDebug, window, cx);
                }))
        });
        let terminals = workspace.terminal_tabs();
        let tabs: Vec<_> = terminals
            .iter()
            .enumerate()
            .map(|(ix, terminal)| {
                let is_active = !debug_shown && !agent_shown && !view_shown && Some(ix) == terminals.active_index();
                let select = cx.listener(move |this, _, window, cx| {
                    this.leave_agent_tab(cx);
                    this.send(Command::SelectTerminalTab { ix }, window, cx);
                });
                let weak = cx.weak_entity();
                let id = terminal.id;
                let close = move |window: &mut Window, cx: &mut App| {
                    let _ = weak.update(cx, |this, cx| this.send(Command::CloseTerminal { id }, window, cx));
                };
                let weak = cx.weak_entity();
                let move_tab = move |from: usize, to: usize, window: &mut Window, cx: &mut App| {
                    let _ = weak.update(cx, |this, cx| this.send(Command::MoveTerminal { from, to }, window, cx));
                };
                let handlers = TabHandlers { on_select: select, on_close: close, on_move: move_tab };
                terminal_tabs::terminal_tab(ix, strip, terminal, is_active, colors, handlers, cx)
            })
            .collect();
        let shown_terminal = terminals.active().and_then(|t| self.terminals.get(&t.id)).map(|view| view.clone().into_any_element());
        drop(workspace);
        let view_tabs = self.render_view_tabs(colors, cx);
        let agent_tabs = self.render_agent_tabs(colors, cx);
        let body = if agent_shown {
            self.render_shown_agent()
        } else if debug_shown {
            Some(self.debug_panel.clone().into_any_element())
        } else if view_shown {
            self.render_shown_view(cx)
        } else {
            shown_terminal
        };
        v_flex()
            .size_full()
            .bg(background)
            .child(
                h_flex()
                    .h(tabs::STRIP_HEIGHT)
                    .flex_none()
                    .bg(colors.strip)
                    .child(
                        tabs::strip("terminal-tabs", strip).flex_1().min_w_0().track_scroll(self.terminal_tabs_scroll.handle()).children(debug_tab).children(tabs).children(view_tabs).children(agent_tabs).child(
                            terminal_tabs::new_terminal_button(
                                "new-terminal",
                                "New Terminal (Ctrl+Shift+`)",
                                cx.listener(|this, _, window, cx| this.on_new_terminal(&NewTerminal, window, cx)),
                            ),
                        ),
                    ),
            )
            .child(div().flex_1().min_h_0().children(body))
    }
}
