//! How busy a machine is, as its row and the panel's header show it.

use code_code_core::plugin::remote::MachineLoad;
use code_code_view_ui::load_bars;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::*;

use super::super::Shell;
use super::rows;
use crate::theme;

/// The bars of `load`, how busy `machine` is, as wide as a project's tile: hovered, they say
/// it in percents; clicked, they have it measured again, which they show while `refreshing`.
pub(super) fn load_button(machine: &str, load: &MachineLoad, refreshing: bool, shell: &WeakEntity<Shell>, cx: &App) -> Stateful<Div> {
    let described = SharedString::from(load.describe());
    let (shell, name) = (shell.clone(), machine.to_owned());
    h_flex()
        .id(SharedString::from(format!("load-of-{machine}")))
        .w(rows::TILE_SIZE)
        .h_full()
        .flex_none()
        .justify_center()
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(described.clone())
        .child(load_bars(load, refreshing, cx.theme().foreground, cx))
        .tooltip(move |window, cx| load_tooltip(described.clone(), cx).build(window, cx))
        .on_click(move |_, _, cx| {
            let _ = shell.update(cx, |s, _| s.refresh_load(&name));
        })
}

/// The tooltip that says how busy a machine is, `described`: its numbers as wide as each
/// other, in a rounded box with room around them.
fn load_tooltip(described: SharedString, cx: &App) -> Tooltip {
    Tooltip::new(described)
        .px(px(12.))
        .py(px(6.))
        .rounded(px(10.))
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(theme::MONO_FONT_SIZE)
}
