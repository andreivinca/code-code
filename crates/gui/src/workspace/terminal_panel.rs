//! The terminal panel of a workspace: its tabs (shells, the build, the running
//! apps, and the Debug tab while debugging) and the view of the one shown.

use code_code_core::terminal::{Exit, TerminalKind};
use code_code_core::workspace::Workspace;
use gpui_kit::component::button::Button;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use super::WorkspaceView;
use super::actions::ShowDebug;
use crate::theme;
use crate::ui::buttons;
use crate::ui::tabs::{self, TabColors};

impl WorkspaceView {
    pub(super) fn render_terminal_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, background) = (theme.muted_foreground, theme.background);
        let colors = TabColors::new(cx);
        let workspace = self.model.read();
        let debugging = workspace.is_debugging();
        let debug_shown = workspace.debug_tab_shown();
        let debug_tab = debugging.then(|| {
            tabs::tab("debug-tab", "debug-tab".into(), debug_shown, colors)
                .child(Icon::new(gpui_kit::assets::IconName::Bug).xsmall().text_color(muted))
                .child("Debug")
                .tooltip(|window, cx| Tooltip::new("Debug").action(&ShowDebug, None).build(window, cx))
                .on_click(cx.listener(|this, _, window, cx| this.update_model(Workspace::show_debug_tab, window, cx)))
        });
        let terminals = workspace.terminals();
        let tabs: Vec<_> = terminals
            .iter()
            .enumerate()
            .map(|(ix, terminal)| {
                let is_active = !debug_shown && Some(ix) == terminals.active_index();
                let group: SharedString = format!("terminal-tab-{ix}").into();
                let icon = match &terminal.kind {
                    TerminalKind::Shell => IconName::SquareTerminal,
                    TerminalKind::Build => IconName::Settings,
                    TerminalKind::Run(_) => IconName::Play,
                };
                let color: Hsla = match terminal.exit() {
                    None if terminal.kind != TerminalKind::Shell => rgb(theme::RUNNING).into(),
                    Some(Exit::Code(code)) if code != 0 => rgb(theme::ERROR).into(),
                    _ => muted,
                };
                let close = tabs::close_button(("close-terminal", ix), group.clone(), is_active, colors).on_click(cx.listener(
                    move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.update_model(|w| w.close_terminal(ix), window, cx);
                    },
                ));
                tabs::tab(("terminal-tab", ix), group, is_active, colors)
                    .child(Icon::new(icon).xsmall().text_color(color))
                    .child(div().max_w(px(220.)).truncate().child(terminal.title.clone()))
                    .child(close)
                    .on_click(cx.listener(move |this, _, window, cx| this.update_model(|w| w.select_terminal_tab(ix), window, cx)))
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, _, window, cx| this.update_model(|w| w.close_terminal(ix), window, cx)),
                    )
            })
            .collect();
        let body = if debug_shown {
            Some(self.debug_panel.clone().into_any_element())
        } else {
            terminals.active().and_then(|t| self.terminals.get(&t.id())).map(|view| view.clone().into_any_element())
        };
        v_flex()
            .size_full()
            .bg(background)
            .child(
                h_flex()
                    .h(tabs::TAB_HEIGHT + px(6.))
                    .flex_none()
                    .bg(colors.strip)
                    .child(
                        tabs::strip("terminal-tabs").flex_1().min_w_0().children(debug_tab).children(tabs).child(
                            // Right after the last tab, centered on the tabs' height.
                            h_flex().flex_none().h(tabs::TAB_HEIGHT).ml_1().items_center().child(
                                buttons::ghost_button(Button::new("new-terminal"))
                                    .icon(IconName::Plus)
                                    .xsmall()
                                    .tooltip("New Terminal (Ctrl+Shift+`)")
                                    .on_click(cx.listener(|this, _, window, cx| this.update_model(Workspace::new_terminal_tab, window, cx))),
                            ),
                        ),
                    ),
            )
            .child(div().flex_1().min_h_0().children(body))
    }
}
