//! The network of this machine: a button in the title bar that says how many parents it has,
//! and the popup with the graph ([`NetworkGraph`]) it opens.

use anyhow::Result;
use code_code_core::Ide;
use code_code_core::machine_name::{HERE, elsewhere};
use code_code_core::plugin::remote::{Caller, CallerChange, Connection, this_computer};
use code_code_core::runtime::Model;
use code_code_view_ui::Pointer;
use code_code_view_ui::network::{self, Listed, Network, NetworkGraph, NetworkSource, Project};
use gpui_kit::assets::IconName;
use gpui_kit::base::Popover;
use gpui_kit::component::button::Button;
use gpui_kit::component::{Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::ui::{buttons, popup};

/// How far below the button its popup opens: clear of the title bar.
const POPUP_OFFSET: Pixels = px(11.);

/// The popup's size, in a window that has room for it.
const SIZE: Size<Pixels> = size(px(1320.), px(610.));

/// What the popup leaves of the window: at its sides, and for the title bar.
const WINDOW_MARGIN: Size<Pixels> = size(px(24.), px(69.));

/// The title bar's button: how many parents are connected, no number without any; clicked, it
/// opens the graph.
pub fn button(ide: &Model<Ide>) -> impl IntoElement {
    let parents = network::parents(of_machine(&ide.read()));
    let ide = ide.clone();
    Popover::new("network-popup")
        .anchor(Anchor::TopLeft)
        .offset(POPUP_OFFSET)
        .trigger_with(move |open, _, cx| {
            buttons::ghost_button(Button::new("network"), cx)
                .icon(IconName::Network)
                .small()
                .selected(open)
                .tooltip(network::described(parents))
                .when(parents > 0, |button| button.label(parents.to_string()))
                .into_any_element()
        })
        .content(move |_, window, cx| {
            let popover = cx.entity_id();
            let graph = window.use_keyed_state(("network-graph", popover), cx, |_, _| NetworkGraph::new(MachineNetwork(ide), Pointer::Mouse));
            let close = buttons::icon_button("network-close", IconName::X, "Close (Escape)", cx).on_click(cx.listener(|popover, _, window, cx| popover.dismiss(window, cx)));
            let room = window.viewport_size();
            popup::frame("network-popup-frame", cx)
                .w(SIZE.width.min(room.width - WINDOW_MARGIN.width))
                .h(SIZE.height.min(room.height - WINDOW_MARGIN.height))
                .overflow_hidden()
                .child(graph)
                .child(div().absolute().top_2().right_2().occlude().child(close))
        })
}

/// The network of the machine an engine runs on.
struct MachineNetwork(Model<Ide>);

impl NetworkSource for MachineNetwork {
    fn network(&self, _: &App) -> Network {
        of_machine(&self.0.read())
    }

    fn place(&self, key: &str, _: &App) -> Option<Point<Pixels>> {
        self.0.read().window().network_places.get(key).map(|&(x, y)| point(px(x), px(y)))
    }

    fn keep_places(&self, places: Vec<(String, Point<Pixels>)>, _: &mut App) {
        let places = places.into_iter().map(|(key, place)| (key, (f32::from(place.x), f32::from(place.y))));
        self.0.update(|ide| ide.change_window(|window| {
            window.network_places.extend(places);
            true
        }));
    }

    fn change(&self, machine: &str, change: CallerChange, cx: &mut App) -> Task<Result<()>> {
        if machine != HERE {
            return Task::ready(Err(anyhow::anyhow!("The parents of {machine} are changed there")));
        }
        let changing = self.0.update(|ide| ide.change_callers(change));
        cx.foreground_executor().spawn(changing)
    }
}

/// The network of this machine, as `ide` knows it.
fn of_machine(ide: &Ide) -> Network {
    let callers = ide.callers();
    let here = Listed {
        name: HERE.to_string(),
        label: this_computer(),
        connected: true,
        test_machine: ide.is_test_machine(None) == Some(true),
        caller: callers.as_ref().map(|callers| callers.own.clone()),
        callers,
        projects: projects_on(ide, HERE),
    };
    let machines = ide.machines().iter().map(|entry| {
        let (name, machine) = (entry.name(), entry.machine());
        let callers = machine.callers();
        let caller = callers.as_ref().map(|callers| callers.own.clone()).or_else(|| machine.computer().map(|computer| Caller::named(&computer)));
        Listed { label: entry.label(), connected: machine.connection() == Connection::Online, test_machine: machine.is_test_machine() == Some(true), callers, caller, projects: projects_on(ide, &name), name }
    });
    Network { here, machines: machines.collect() }
}

/// The projects on machine `name`, in the list's order.
fn projects_on(ide: &Ide, name: &str) -> Vec<Project> {
    let machine = elsewhere(name.to_string());
    ide.projects()
        .iter()
        .filter(|project| project.is_on(machine.as_deref()))
        .map(|project| Project { key: format!("{name}:{}", project.path().display()), name: project.name().to_string() })
        .collect()
}
