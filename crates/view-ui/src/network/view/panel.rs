//! The panel at the left of the graph: the parents of the machine the window is on and the
//! connections to it that are blocked, each with what there is to do about it.

use code_code_core::plugin::remote::{Caller, CallerChange};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use super::super::NetworkSource;
use super::super::graph::{Graph, Machine};
use super::{NetworkGraph, PARENT, blocking, machine_icon, removal};
use crate::buttons;

const WIDTH: Pixels = px(240.);
const ROW_HEIGHT: Pixels = px(32.);

/// The index of the machine the window is on, in its graph.
const HERE: usize = 0;

impl<S: NetworkSource> NetworkGraph<S> {
    pub(super) fn render_panel(&self, graph: &Graph, cx: &mut Context<Self>) -> impl IntoElement + use<S> {
        let parents = graph.machines.iter().filter(|machine| machine.parent_of.contains(&HERE));
        let parents: Vec<_> = parents.enumerate().map(|(row, parent)| self.render_parent(row, parent, graph, cx)).collect();
        let blocked = graph.blocked.iter().filter(|(index, _)| *index == HERE);
        let blocked: Vec<_> = blocked.enumerate().map(|(row, (_, caller))| self.render_blocked_connection(row, caller, graph, cx)).collect();
        v_flex()
            .id("network-panel")
            .flex_none()
            .w(WIDTH)
            .h_full()
            .p_2()
            .gap_4()
            .border_r_1()
            .border_color(cx.theme().border)
            .overflow_y_scroll()
            .child(section("Parents", "No parent is connected", parents, cx))
            .child(section("Blocked connections", "No connection is blocked", blocked, cx))
    }

    /// The `row`th parent.
    fn render_parent(&self, row: usize, parent: &Machine, graph: &Graph, cx: &mut Context<Self>) -> Div {
        let name = h_flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .child(Icon::new(machine_icon(parent, false)).small().flex_none().text_color(rgb(PARENT)))
            .child(div().min_w_0().truncate().child(parent.label.clone()));
        let actions = parent.caller.as_ref().filter(|caller| !caller.key().is_empty()).map(|caller| {
            let (removed, blocked) = (caller.key().to_string(), caller.key().to_string());
            let (here, machine) = (graph.machines[HERE].key.clone(), graph.machines[HERE].key.clone());
            let remove = buttons::icon_button(("network-panel-remove", row), IconName::Unplug, format!("Remove: {}", removal(caller, "this machine")), cx)
                .disabled(caller.identity.is_none())
                .on_click(cx.listener(move |this, _, _, cx| this.change(&here, CallerChange::Remove(removed.clone()), cx)));
            let block = buttons::icon_button(("network-panel-block", row), IconName::Ban, format!("Block connection: {}", blocking("this machine")), cx)
                .on_click(cx.listener(move |this, _, _, cx| this.change(&machine, CallerChange::Block(blocked.clone()), cx)));
            h_flex().flex_none().child(remove).child(block)
        });
        panel_row().child(name).children(actions)
    }

    /// The `row`th connection that is blocked, which is `caller`'s.
    fn render_blocked_connection(&self, row: usize, caller: &Caller, graph: &Graph, cx: &mut Context<Self>) -> Div {
        let (machine, key) = (graph.machines[HERE].key.clone(), caller.key().to_string());
        let unblock = Button::new(("network-unblock", row))
            .secondary()
            .small()
            .label("Unblock")
            .tooltip(format!("Let {} connect to this machine again", caller.computer))
            .on_click(cx.listener(move |this, _, _, cx| this.change(&machine, CallerChange::Unblock(key.clone()), cx)));
        panel_row().child(div().flex_1().min_w_0().truncate().text_color(cx.theme().muted_foreground).child(caller.computer.clone())).child(unblock)
    }
}

fn panel_row() -> Div {
    h_flex().h(ROW_HEIGHT).px_2().gap_2()
}

/// The `rows` under `title`, or what `none` says without any.
fn section(title: &'static str, none: &'static str, rows: Vec<Div>, cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
    let empty = rows.is_empty().then(|| panel_row().text_color(muted.opacity(0.7)).child(none));
    v_flex().child(panel_row().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(muted).child(title)).children(rows).children(empty)
}
