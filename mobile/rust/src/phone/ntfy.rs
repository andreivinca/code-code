//! Hearing of waiting agents while code-code is closed, which the ntfy app does
//! ([`code_code_core::phone_notifications`]): under the inbox, the way to install it and,
//! once it is there, to turn the notifications of each connected machine on. It shows
//! only where the platform says which links its apps open ([`CanOpen`]).

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use code_code_core::phone_notifications::subscribe_link;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{AnyElement, App, Context, Entity, FontWeight, Global, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Task, Window, div, px};
use gpui_kit_material::components::{ButtonSize, ButtonVariant, MaterialButton};

use super::agents::AgentWatch;
use super::colors::Palette;
use super::ui;
use crate::fleet::Fleet;
use crate::tools::{self, PhoneNotifications};

/// Where the app is installed from.
const STORE: &str = "https://play.google.com/store/apps/details?id=io.heckel.ntfy";

/// A link that only the app opens.
const APP_LINK: &str = "ntfy://ntfy.sh/";

/// Whether an app on the phone opens a link.
#[derive(Clone)]
pub struct CanOpen(pub Rc<dyn Fn(&str) -> bool>);

impl Global for CanOpen {}

/// Whether the ntfy app is on the phone; `None` where the platform does not say.
fn is_installed(cx: &App) -> Option<bool> {
    cx.try_global::<CanOpen>().map(|can_open| (can_open.0)(APP_LINK))
}

/// How far the phone is with the notifications of a machine.
enum Told {
    Asking(#[expect(dead_code, reason = "dropping it stops the question")] Task<()>),
    Known(PhoneNotifications),
    TurningOn(#[expect(dead_code, reason = "dropping it stops the wait")] Task<()>),
    Failed(SharedString),
}

/// The notifications while code-code is closed.
pub(super) struct Ntfy {
    fleet: Entity<Fleet>,
    agents: Entity<AgentWatch>,
    installed: Option<bool>,
    /// What each machine connected says, by its id.
    machines: HashMap<String, Told>,
}

impl Ntfy {
    pub fn new(fleet: Entity<Fleet>, agents: Entity<AgentWatch>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&agents, |ntfy, _, cx| ntfy.ask_new(cx)).detach();
        // The user comes back from the store, or from a machine whose code-code they updated.
        cx.observe_window_activation(window, |ntfy, window, cx| {
            if window.is_window_active() {
                ntfy.installed = is_installed(cx);
                ntfy.machines.retain(|_, told| !matches!(told, Told::Failed(_)));
                ntfy.ask_new(cx);
                cx.notify();
            }
        })
        .detach();
        let mut ntfy = Self { fleet, agents, installed: is_installed(cx), machines: HashMap::new() };
        ntfy.ask_new(cx);
        ntfy
    }

    /// The machines connected, by id and name, each once, however many ways it is reached.
    fn connected(&self, cx: &App) -> Vec<(String, String)> {
        let mut named = HashSet::new();
        let nearest = self.agents.read(cx).nearest(cx).into_iter().map(|(machine, _)| (machine.id().to_owned(), machine.name().to_owned()));
        nearest.filter(|(_, name)| named.insert(name.to_lowercase())).collect()
    }

    /// Ask the machines connected since, and forget those that are not any more.
    fn ask_new(&mut self, cx: &mut Context<Self>) {
        if self.installed != Some(true) {
            return;
        }
        let connected = self.connected(cx);
        self.machines.retain(|id, _| connected.iter().any(|(connected, _)| connected == id));
        for (id, _) in connected {
            if self.machines.contains_key(&id) {
                continue;
            }
            let Some(machine) = self.fleet.read(cx).connected(&id).cloned() else {
                continue;
            };
            let asking = machine.read(cx).with_session(tools::phone_notifications);
            let asked = id.clone();
            let task = cx.spawn(async move |ntfy, cx| {
                let answer = asking.await;
                let _ = ntfy.update(cx, |ntfy, cx| ntfy.heard(asked, answer, cx));
            });
            self.machines.insert(id, Told::Asking(task));
        }
        cx.notify();
    }

    /// Keep what machine `id` answered.
    fn heard(&mut self, id: String, answer: anyhow::Result<PhoneNotifications>, cx: &mut Context<Self>) {
        let told = answer.map_or_else(|error| Told::Failed(format!("{error:#}").into()), Told::Known);
        self.machines.insert(id, told);
        cx.notify();
    }

    /// Turn the notifications of machine `id`, `name`, on, and have the app listen to them.
    fn turn_on(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        let Some(machine) = self.fleet.read(cx).connected(&id).cloned() else {
            return;
        };
        let machine = machine.read(cx);
        let Some(seen) = machine.session() else {
            return;
        };
        let turning = machine.change(&seen, tools::turn_on_phone_notifications);
        let turned = id.clone();
        let task = cx.spawn(async move |ntfy, cx| {
            let answer = turning.await;
            let _ = ntfy.update(cx, |ntfy, cx| {
                if let Ok(settings) = &answer {
                    open_topic(&settings.address, &name, cx);
                }
                ntfy.heard(turned, answer, cx);
            });
        });
        self.machines.insert(id, Told::TurningOn(task));
        cx.notify();
    }

    /// The row of machine `id`, `name`: how its notifications stand, and what to do next.
    fn machine(&self, id: String, name: String, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let button = |label: &'static str, disabled: bool| {
            MaterialButton::new(SharedString::from(format!("ntfy-{id}"))).variant(ButtonVariant::Tonal).button_size(ButtonSize::ExtraSmall)
                .disabled(disabled).accessibility_label(format!("{label}: {name}")).child(label)
        };
        let (state, action): (SharedString, _) = match self.machines.get(&id) {
            None | Some(Told::Asking(_)) => ("Asking…".into(), None),
            Some(Told::Failed(error)) => (error.clone(), None),
            Some(Told::TurningOn(_)) => ("Turning on…".into(), Some(button("Turn on", true))),
            Some(Told::Known(settings)) if settings.enabled => {
                let (address, name) = (settings.address.clone(), name.clone());
                ("On".into(), Some(button("Open in ntfy", false).on_click(move |_, _, cx| open_topic(&address, &name, cx))))
            }
            Some(Told::Known(_)) => {
                let (id, name) = (id.clone(), name.clone());
                ("Off".into(), Some(button("Turn on", false).on_click(cx.listener(move |ntfy, _, _, cx| ntfy.turn_on(id.clone(), name.clone(), cx)))))
            }
        };
        h_flex().gap_2().items_center()
            .child(v_flex().flex_1().min_w_0()
                .child(div().truncate().text_size(px(15.)).child(name.clone()))
                .child(ui::detail(state, p.muted_foreground).line_clamp(2)))
            .children(action)
            .into_any_element()
    }
}

/// Have the ntfy app show the topic at `address`, of machine `name`, and listen to it.
fn open_topic(address: &str, name: &str, cx: &mut App) {
    match subscribe_link(address, &format!("code-code on {name}")) {
        Some(link) => cx.open_url(&link),
        None => tracing::warn!("the machine's notifications have no address the ntfy app opens"),
    }
}

impl Render for Ntfy {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let Some(installed) = self.installed else {
            return div();
        };
        let (text, rows) = if installed {
            let machines = self.connected(cx);
            ("The ntfy app tells you when an agent has waited 30 seconds for you.", machines.into_iter().map(|(id, name)| self.machine(id, name, &p, cx)).collect())
        } else {
            let install = MaterialButton::new("ntfy-install").variant(ButtonVariant::Tonal).button_size(ButtonSize::ExtraSmall)
                .accessibility_label("Install ntfy").child("Install ntfy").on_click(|_, _, cx| cx.open_url(STORE));
            ("To hear of waiting agents then too, install the free ntfy app.", vec![h_flex().justify_end().child(install).into_any_element()])
        };
        v_flex().mt_4().px(px(12.)).py(px(10.)).gap_2().rounded(px(18.)).bg(p.elevated)
            .child(v_flex()
                .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child("While code-code is closed"))
                .child(ui::detail(text, p.muted_foreground)))
            .children(rows)
    }
}
