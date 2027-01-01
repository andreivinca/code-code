//! The tabs of a project's terminal panel, the bottom panel.

use code_code_core::terminal::{Exit, TerminalKind};
use code_code_core::workspace::TerminalTab;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, IconName, Sizable as _, h_flex};
use gpui_kit::*;

use super::TabStrip;
use crate::theme;
use crate::ui::tabs::{self, TabColors};
use crate::ui::{buttons, sliding};

/// What using a terminal's tab does.
pub(super) struct TabHandlers<S, C, M> {
    /// A click selects it.
    pub(super) on_select: S,
    /// The close button and the middle button close it.
    pub(super) on_close: C,
    /// Dragging it along the strip moves it (`on_move(from, to)`).
    pub(super) on_move: M,
}

/// The tab of `terminal`, at `ix` of its panel's `strip`: an icon for its kind, colored
/// by how it runs, its title (whole in its tooltip) and its close button. A click selects it; the close button
/// and the middle button close it; dragging it along the strip moves it (`handlers`).
pub(super) fn terminal_tab<S, C, M>(ix: usize, strip: TabStrip, terminal: &TerminalTab, active: bool, colors: TabColors, handlers: TabHandlers<S, C, M>, cx: &App) -> AnyElement
where
    S: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    C: Fn(&mut Window, &mut App) + Clone + 'static,
    M: Fn(usize, usize, &mut Window, &mut App) + 'static,
{
    let TabHandlers { on_select, on_close, on_move } = handlers;
    let group: SharedString = format!("terminal-tab-{ix}").into();
    let icon = match &terminal.kind {
        TerminalKind::Shell => Icon::new(IconName::SquareTerminal),
        TerminalKind::Build => Icon::new(IconName::Settings),
        TerminalKind::Run(_) => Icon::new(IconName::Play),
        TerminalKind::Tests => Icon::new(AssetIcon::FlaskConical),
    };
    let color: Hsla = match terminal.exit {
        None if terminal.kind != TerminalKind::Shell => rgb(theme::RUNNING).into(),
        Some(Exit::Code(code)) if code != 0 => rgb(theme::ERROR).into(),
        _ => colors.muted,
    };
    let close_click = on_close.clone();
    let title = terminal.title.clone();
    let close = tabs::close_button(("close-terminal", ix), group.clone(), active, colors).on_click(move |_, window, cx| {
        cx.stop_propagation();
        close_click(window, cx);
    });
    let tab = tabs::tab(("terminal-tab", ix), group, active, colors)
        .child(icon.xsmall().text_color(color))
        .child(div().max_w(px(220.)).truncate().child(terminal.title.clone()))
        .child(close)
        .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx))
        .on_click(on_select)
        .on_mouse_down(MouseButton::Middle, move |_, window, cx| on_close(window, cx));
    let tab = tabs::reorderable(tab, strip, ix, active, colors, on_move, cx);
    sliding::lifted(tab, &strip, ix, cx)
}

/// The button after the last tab that opens a new shell.
pub(super) fn new_terminal_button(id: &'static str, tooltip: &'static str, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static, cx: &App) -> Div {
    // Right after the last tab, centered on the tabs' height.
    h_flex()
        .flex_none()
        .h(tabs::TAB_HEIGHT)
        .ml_1()
        .items_center()
        .child(buttons::icon_button(id, IconName::Plus, tooltip, cx).on_click(on_click))
}
