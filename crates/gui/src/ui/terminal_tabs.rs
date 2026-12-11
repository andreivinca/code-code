//! The tabs of a terminal panel: the bottom panel of a project and the panel of
//! this machine's own terminals draw their terminals' tabs the same way.

use code_code_core::terminal::{Exit, TerminalKind};
use code_code_core::workspace::TerminalTab;
use gpui_kit::component::button::Button;
use gpui_kit::component::{Icon, IconName, Sizable as _, h_flex};
use gpui_kit::*;

use crate::theme;
use crate::ui::buttons;
use crate::ui::tabs::{self, DraggedTab, TabColors, TabStrip};

/// The tab of `terminal`, at `ix` of its panel's `strip`: an icon for its kind, colored
/// by how it runs, its title and its close button. A click selects it; the close button
/// and the middle button close it; dropping another tab of the strip on it moves that
/// one here (`on_move(from, to)`).
pub fn terminal_tab(
    ix: usize,
    strip: TabStrip,
    terminal: &TerminalTab,
    active: bool,
    colors: TabColors,
    on_select: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_close: impl Fn(&mut Window, &mut App) + Clone + 'static,
    on_move: impl Fn(usize, usize, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let group: SharedString = format!("terminal-tab-{ix}").into();
    let icon = match &terminal.kind {
        TerminalKind::Shell => IconName::SquareTerminal,
        TerminalKind::Build => IconName::Settings,
        TerminalKind::Run(_) => IconName::Play,
    };
    let color: Hsla = match terminal.exit {
        None if terminal.kind != TerminalKind::Shell => rgb(theme::RUNNING).into(),
        Some(Exit::Code(code)) if code != 0 => rgb(theme::ERROR).into(),
        _ => colors.muted,
    };
    let close_click = on_close.clone();
    let close = tabs::close_button(("close-terminal", ix), group.clone(), active, colors).on_click(move |_, window, cx| {
        cx.stop_propagation();
        close_click(window, cx);
    });
    let tab = tabs::tab(("terminal-tab", ix), group, active, colors)
        .child(Icon::new(icon).xsmall().text_color(color))
        .child(div().max_w(px(220.)).truncate().child(terminal.title.clone()))
        .child(close)
        .on_click(on_select)
        .on_mouse_down(MouseButton::Middle, move |_, window, cx| on_close(window, cx));
    let dragged = DraggedTab { strip, ix, title: terminal.title.clone().into() };
    tabs::reorderable(tab, dragged, colors, on_move)
}

/// The button after the last tab that opens a new shell.
pub fn new_terminal_button(id: &'static str, tooltip: &'static str, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Div {
    // Right after the last tab, centered on the tabs' height.
    h_flex()
        .flex_none()
        .h(tabs::TAB_HEIGHT)
        .ml_1()
        .items_center()
        .child(buttons::ghost_button(Button::new(id)).icon(IconName::Plus).xsmall().tooltip(tooltip).on_click(on_click))
}
