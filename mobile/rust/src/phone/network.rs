//! The network of the phone: the desktop's graph of the machines, their projects and who
//! connects to them, on a screen. The parents are those of the machines added on the phone.

use anyhow::Result;
use code_code_core::plugin::remote::CallerChange;
use code_code_view_ui::Pointer;
use code_code_view_ui::network::{Network, NetworkGraph, NetworkSource};
use gpui_kit::component::v_flex;
use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Pixels, Point, Render, Styled as _, Task, Window, div, point, px};

use super::colors::Palette;
use super::{Ask, PhoneScreen, ui};
use crate::fleet::Fleet;

pub(super) struct NetworkScreen {
    graph: Entity<NetworkGraph<FleetNetwork>>,
}

impl EventEmitter<Ask> for NetworkScreen {}

impl PhoneScreen for NetworkScreen {}

impl NetworkScreen {
    pub fn new(fleet: Entity<Fleet>, cx: &mut Context<Self>) -> Self {
        cx.observe(&fleet, |_, _, cx| cx.notify()).detach();
        Self { graph: cx.new(|_| NetworkGraph::new(FleetNetwork(fleet), Pointer::Finger)) }
    }
}

impl Render for NetworkScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        v_flex().size_full().child(ui::header(Some(ui::back(cx)), "Network", None, &p)).child(div().flex_1().min_h_0().child(self.graph.clone()))
    }
}

/// The network of the phone's machines.
struct FleetNetwork(Entity<Fleet>);

impl NetworkSource for FleetNetwork {
    fn network(&self, cx: &App) -> Network {
        self.0.read(cx).network(cx)
    }

    fn place(&self, key: &str, cx: &App) -> Option<Point<Pixels>> {
        self.0.read(cx).network_place(key).map(|(x, y)| point(px(x), px(y)))
    }

    fn keep_places(&self, places: Vec<(String, Point<Pixels>)>, cx: &mut App) {
        let places = places.into_iter().map(|(key, place)| (key, (f32::from(place.x), f32::from(place.y))));
        self.0.update(cx, |fleet, _| fleet.keep_network_places(places));
    }

    fn change(&self, machine: &str, change: CallerChange, cx: &mut App) -> Task<Result<()>> {
        self.0.read(cx).change_callers(machine, change, cx)
    }
}
