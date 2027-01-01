//! How busy a machine is, as its row and the panel's header show it.

use agent_chat_ui::spinner::Spinner;
use code_code_core::machine_name::{HERE, own_name};
use code_code_core::plugin::remote::MachineLoad;
use code_code_view_ui::{load_bars, load_part};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use super::super::Shell;
use super::rows;
use crate::ui::buttons;

/// How wide the tooltip that says it in full is.
const DETAILS_WIDTH: Pixels = px(280.);

/// The size of the icon of the button that measures again.
const REFRESH_ICON: Pixels = px(14.);

/// The bars of `load`, how busy `machine` is, as wide as a project's tile: hovered, they say
/// it in full; clicked, they have it measured again, which they show while `refreshing`.
pub(super) fn load_button(machine: &str, load: &MachineLoad, refreshing: bool, shell: &WeakEntity<Shell>, cx: &App) -> AnyElement {
    let (shell, name) = (shell.clone(), machine.to_owned());
    let (details_of, in_shell) = (name.clone(), shell.clone());
    h_flex()
        .id(SharedString::from(format!("load-of-{machine}")))
        .w(rows::TILE_SIZE)
        .h_full()
        .flex_none()
        .justify_center()
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(SharedString::from(load.describe()))
        .child(load_bars(load, refreshing, cx.theme().foreground, cx))
        .hoverable_tooltip(move |window, cx| {
            let details = cx.new(|cx| LoadDetails::new(details_of.clone(), in_shell.clone(), cx));
            Tooltip::element(move |_, _| details.clone()).p_0().rounded(px(10.)).build(window, cx)
        })
        .on_click(move |_, _, cx| {
            let _ = shell.update(cx, |s, _| s.refresh_load(&name));
        })
        .test_support()
        .into_any_element()
}

/// How busy a machine is, in full, as the phone's sheet says it: its name, the button that has
/// it measure itself again, and what is used of each of its parts. It follows the machine
/// while it shows.
struct LoadDetails {
    /// The machine, as it is added here.
    machine: String,
    shell: WeakEntity<Shell>,
    /// The panel hears when a machine measured itself.
    _changes: Option<Subscription>,
}

impl LoadDetails {
    fn new(machine: String, shell: WeakEntity<Shell>, cx: &mut Context<Self>) -> Self {
        let panel = shell.upgrade().map(|shell| shell.read(cx).projects.clone());
        let changes = panel.map(|panel| cx.observe(&panel, |_, _, cx| cx.notify()));
        Self { machine, shell, _changes: changes }
    }

    /// The button that has the machine measure itself again, a spinner in it until it did.
    fn refresh_button(&self, refreshing: bool, cx: &mut Context<Self>) -> Button {
        let drawing = match refreshing {
            true => Spinner::new().with_size(REFRESH_ICON).color(cx.theme().muted_foreground).into_any_element(),
            false => Icon::new(IconName::RefreshCw).with_size(REFRESH_ICON).into_any_element(),
        };
        buttons::ghost_button(Button::new("refresh-load"), cx).small().w(buttons::BUTTON_SIZE).h(buttons::BUTTON_SIZE).child(drawing).on_click(cx.listener(move |this, _, _, cx| {
            if !refreshing {
                let _ = this.shell.update(cx, |shell, _| shell.refresh_load(&this.machine));
            }
        }))
    }
}

impl Render for LoadDetails {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let machine = self.shell.upgrade().and_then(|shell| shell.read(cx).ide().read().machine(&self.machine).cloned());
        let refreshing = machine.as_ref().is_some_and(|machine| machine.is_refreshing_load());
        let name = machine.as_ref().and_then(|machine| machine.computer()).unwrap_or_else(|| match self.machine.as_str() {
            HERE => "This machine".to_owned(),
            name => own_name(name).to_owned(),
        });
        let (foreground, muted) = (cx.theme().popover_foreground, cx.theme().muted_foreground);
        let parts = machine.and_then(|machine| machine.load()).map(|load| {
            let parts = load.bars().map(|bar| {
                div()
                    .id(SharedString::from(format!("load-part-{}", bar.name)))
                    .role(Role::Label)
                    .aria_label(SharedString::from(format!("{} {}%", bar.name, bar.percent)))
                    .child(load_part(bar, foreground, muted))
                    .test_support()
            });
            v_flex().gap_3().children(parts.collect::<Vec<_>>())
        });
        let header = h_flex().justify_between().gap_2().child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(name)).child(self.refresh_button(refreshing, cx));
        v_flex().occlude().w(DETAILS_WIDTH).pt_2().pb_3().px_3().gap_2().child(header).children(parts)
    }
}
