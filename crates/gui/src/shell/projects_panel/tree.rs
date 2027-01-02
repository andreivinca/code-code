//! The tree of the Projects panel: the levels of the machines, each with its projects
//! and the machines it added, and the row of a machine.

use std::rc::Rc;

use agent_chat_ui::active::{DotState, LeadOf, lead_mark};
use agent_chat_ui::theme::Palette;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::Button;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::super::{ProjectThreads, Shell};
use super::ProjectsPanel;
use super::keys::Choice;
use super::load::load_button;
use super::numbers::{self, Numbered};
use super::open::open_button;
use super::rows::{self, ProjectList, Row};
use code_code_core::ide::{ProjectsView, test_machine_label};
use code_code_core::machine_name::{is_under, own_name, reached_through};
use code_code_core::plugin::remote::{Connection, MachineLoad};
use code_code_touch_kit::{BRANCH_LINE, Branch, RoomyContextMenu as _, menu_entry, tree, tree_part};

use crate::theme;
use crate::ui::{buttons, sliding};

/// The height of a machine's row.
const MACHINE_HEIGHT: Pixels = px(36.);

/// The width of the line around a machine's row.
const MACHINE_BORDER: Pixels = px(1.);

/// The space under a machine's row.
const MACHINE_GAP: Pixels = px(2.);

/// The height of the line saying that a machine has no project open.
const EMPTY_HEIGHT: Pixels = px(28.);

/// The size of the Lead's mark on a machine's row: it fills more of its box than the + beside it,
/// and looks a little bigger than that one.
const LEAD_MARK_SIZE: Pixels = px(14.);

/// A machine added, here or by a machine added, as the panel shows it.
pub(super) struct Machine {
    /// Its name ([`RemoteMachine::name`](code_code_core::plugin::remote::RemoteMachine::name)).
    pub(super) name: String,
    /// What the panel calls it ([`MachineEntry::label`](code_code_core::ide::MachineEntry::label)).
    pub(super) label: String,
    pub(super) connection: Connection,
    /// The warning to show when its code-code speaks another protocol
    /// ([`RemoteMachine::mismatch`](code_code_core::plugin::remote::RemoteMachine::mismatch)).
    pub(super) mismatch: Option<String>,
    /// How busy it is, once it said.
    pub(super) load: Option<MachineLoad>,
    /// Whether it measures that again, as the user asked.
    pub(super) refreshing_load: bool,
    /// Whether it is a test machine, once it said.
    pub(super) test_machine: Option<bool>,
    /// Which kind of machine its Lead is of, as far as the window knows.
    pub(super) lead: LeadOf,
}

/// What the tree of the list is drawn from.
pub(super) struct Tree<'a> {
    pub(super) view: &'a ProjectsView,
    pub(super) machines: &'a [Machine],
    /// The machine whose Lead the Lead panel shows, the root; `None` for this one.
    pub(super) lead: Option<&'a str>,
    pub(super) shell: &'a WeakEntity<Shell>,
    pub(super) panel: WeakEntity<ProjectsPanel>,
    pub(super) threads: &'a Entity<ProjectThreads>,
    /// The machine whose projects show their numbers, while Alt is held.
    pub(super) numbered: Option<&'a Numbered>,
    /// The row chosen with the keyboard, while the keys go to the panel.
    pub(super) chosen: Option<&'a Choice>,
}

/// A machine's level of the tree: its projects, then the machines it added, each with
/// its own level while it shows one.
pub(super) struct Level<'a> {
    /// The machine; `None` for this one.
    pub(super) machine: Option<&'a str>,
    /// Its projects, in the list's order.
    pub(super) own: Vec<Row>,
    /// The machines it added that the tree shows, each with its level while expanded.
    pub(super) added: Vec<(&'a Machine, Option<Level<'a>>)>,
}

impl Level<'_> {
    /// The machines whose rows the tree shows from this level down, this level's first,
    /// in the tree's order.
    pub(super) fn machines(&self) -> Vec<Option<String>> {
        let mut machines = vec![self.machine.map(str::to_string)];
        for (entry, level) in &self.added {
            match level {
                Some(level) => machines.extend(level.machines()),
                None => machines.push(Some(entry.name.clone())),
            }
        }
        machines
    }

    /// The level of `machine` (`None` for this one), when the tree shows its projects.
    pub(super) fn of(&self, machine: Option<&str>) -> Option<&Self> {
        if self.machine == machine {
            return Some(self);
        }
        self.added.iter().filter_map(|(_, level)| level.as_ref()).find_map(|level| level.of(machine))
    }

    /// The machine of the project shown, when the tree shows its projects.
    pub(super) fn active_machine(&self) -> Option<Option<String>> {
        if self.own.iter().any(|row| row.active) {
            return Some(self.machine.map(str::to_string));
        }
        self.added.iter().filter_map(|(_, level)| level.as_ref()).find_map(Level::active_machine)
    }
}

impl<'a> Tree<'a> {
    /// The level of `machine` (`None` for this one): its projects among `shown`, then the
    /// machines it added, each with its own level while expanded (or while searching finds
    /// projects in it).
    pub(super) fn level(&self, machine: Option<&'a str>, shown: Vec<Row>) -> Level<'a> {
        let searching = !self.view.search.trim().is_empty();
        let (own, mut rest): (Vec<Row>, Vec<Row>) = shown.into_iter().partition(|row| row.machine.as_deref() == machine);
        let mut added = Vec::new();
        for entry in self.machines.iter().filter(|entry| reached_through(&entry.name) == machine) {
            let (inside, others): (Vec<Row>, Vec<Row>) = std::mem::take(&mut rest).into_iter().partition(|row| is_under(row.machine.as_deref(), Some(&entry.name)));
            rest = others;
            if !searching || !inside.is_empty() {
                let expanded = searching || self.view.is_expanded(&entry.name);
                let level = expanded.then(|| self.level(Some(&entry.name), inside));
                added.push((entry, level));
            }
        }
        Level { machine, own, added }
    }

    /// Whether `choice` is the row chosen with the keyboard.
    pub(super) fn is_chosen(&self, choice: &Choice) -> bool {
        self.chosen == Some(choice)
    }

    /// The rows of the root's `level`: its projects, then the machines it added, each over
    /// its own level while expanded.
    pub(super) fn root(&self, level: Level, cx: &App) -> Vec<AnyElement> {
        let Level { machine, own, added } = level;
        let projects = self.projects(machine, own, cx);
        let list = (!projects.is_empty()).then(|| project_list(machine, v_flex()).children(projects.into_iter().map(|project| project.content)).into_any_element());
        let machines = self.added(added, cx).into_iter().map(|machine| div().mt_2().child(machine.content).into_any_element());
        list.into_iter().chain(machines).collect()
    }

    /// The rows of a machine's `level`, under the machine's row, on the branches of a line
    /// down from the middle of the machine's icon.
    fn inside(&self, level: Level, cx: &App) -> Div {
        let Level { machine, own, added } = level;
        let (surface, muted) = (cx.theme().sidebar, cx.theme().muted_foreground);
        let projects = self.projects(machine, own, cx);
        let machines = self.added(added, cx);
        // The projects have an element of their own, which a dragged one stays within.
        let list = (!projects.is_empty()).then(|| project_list(machine, tree_part(projects, !machines.is_empty(), MACHINE_GAP, surface, muted)));
        let rise = match list {
            Some(_) => px(0.),
            None => MACHINE_GAP,
        };
        v_flex().ml(rows::INSET + (rows::TILE_SIZE - BRANCH_LINE) / 2.).children(list).child(tree(machines, rise, surface, muted))
    }

    /// The rows of `own`, the projects of `machine`, or a line saying that none is open, or
    /// that they are not known while the machine is not reached.
    fn projects(&self, machine: Option<&str>, own: Vec<Row>, cx: &App) -> Vec<Branch> {
        if own.is_empty() && self.view.search.trim().is_empty() {
            let why = match self.machines.iter().find(|entry| Some(entry.name.as_str()) == machine).map(|entry| &entry.connection) {
                None | Some(Connection::Online) => "No projects open",
                Some(away) => connection_state(away),
            };
            let empty = h_flex().h(EMPTY_HEIGHT).pl(rows::INSET).text_sm().text_color(cx.theme().muted_foreground).child(why);
            return vec![Branch { content: empty.into_any_element(), row_height: EMPTY_HEIGHT }];
        }
        let list = ProjectList(machine.map(str::to_string));
        let order: Rc<[usize]> = own.iter().map(|row| row.ix).collect();
        let numbered = self.numbered.is_some_and(|numbered| numbered.numbers(machine));
        own.into_iter()
            .enumerate()
            .map(|(position, row)| {
                let number = numbered.then(|| numbers::number_of(position)).flatten();
                Branch { content: rows::project_row(row, position, number, &list, &order, self, cx), row_height: rows::HEIGHT }
            })
            .collect()
    }

    /// The rows of the machines `added`, each over its own level while expanded.
    fn added(&self, added: Vec<(&Machine, Option<Level>)>, cx: &App) -> Vec<Branch> {
        added
            .into_iter()
            .map(|(entry, level)| {
                let row = self.machine_row(entry, level.is_some(), cx);
                let inside = level.map(|level| self.inside(level, cx));
                Branch { content: v_flex().child(row).children(inside).into_any_element(), row_height: MACHINE_HEIGHT }
            })
            .collect()
    }

    /// The row of `machine`, drawn as a band unlike a project's row: the computer it is,
    /// lined up with the projects' tiles, or how busy that is once it said (hovered, in
    /// percents; clicked, measured again), a green dot while this engine reaches it or a
    /// yellow one while it connects, its name, a warning when its code-code speaks another
    /// protocol, the address it is reached at, unless that is its name, and through which machine, when it is not the
    /// root, or that it connects while it does (hovered, it says how this engine
    /// reaches it, or the warning in full); then a button that connects
    /// again once it is offline, and the buttons that show its Lead, unless the Lead panel
    /// shows it, and open a project on it. Clicked, it expands or collapses (`expanded`
    /// says which it is). Right-clicked, it edits the machine, disconnects from it while
    /// it is connected, makes it a test machine, or removes it.
    fn machine_row(&self, machine: &Machine, expanded: bool, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted, hover, border) = (theme.foreground, theme.muted_foreground, theme.list_hover, theme.border);
        let state: SharedString = machine.mismatch.clone().map_or_else(|| connection_state(&machine.connection).into(), SharedString::from);
        let warning = machine.mismatch.is_some().then(|| div().flex_none().text_xs().text_color(theme.warning).child("Other version"));
        let name_color = match machine.connection {
            Connection::Offline(_) => muted,
            _ => fg,
        };
        let light: Option<Hsla> = match machine.connection {
            Connection::Online => Some(rgb(theme::RUNNING).into()),
            Connection::Connecting => Some(theme.warning),
            Connection::Idle | Connection::Offline(_) => None,
        };
        let light = light.map(|color| div().size(px(6.)).flex_none().rounded_full().bg(color));
        let via = reached_through(&machine.name).filter(|through| Some(*through) != self.lead).map(|through| format!("via {through}"));
        let address = Some(own_name(&machine.name)).filter(|address| *address != machine.label).map(str::to_string);
        let beside_name: SharedString = match machine.connection {
            Connection::Connecting => connection_state(&machine.connection).into(),
            _ => address.into_iter().chain(via).collect::<Vec<_>>().join(" ").into(),
        };
        let name = machine.name.clone();
        let load = machine.load.map(|load| load_button(&name, &load, machine.refreshing_load, self.shell, cx));
        let icon = load.is_none().then(|| div().w(rows::TILE_SIZE).flex_none().flex().justify_center().child(Icon::new(AssetIcon::Monitor).with_size(rows::TILE_ICON_SIZE).text_color(name_color)));
        let (panel, toggled) = (self.panel.clone(), name.clone());
        let label = h_flex()
            .id(SharedString::from(format!("expand-{name}")))
            .role(Role::Button)
            .aria_label(machine.label.clone())
            .aria_expanded(expanded)
            .flex_1()
            .min_w_0()
            .h_full()
            .gap(rows::GAP)
            .cursor_pointer()
            .children(icon)
            .child(
                h_flex()
                    .min_w_0()
                    .gap_1p5()
                    .children(light)
                    .child(div().min_w_0().truncate().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(name_color).child(machine.label.clone())),
            )
            .children(warning)
            .child(
                div()
                    .id(SharedString::from(format!("beside-{name}")))
                    .role(Role::Label)
                    .aria_label(beside_name.clone())
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .text_color(muted)
                    .child(beside_name),
            )
            .tooltip(move |window, cx| Tooltip::new(state.clone()).build(window, cx))
            .on_click(move |_, _, cx| {
                let _ = panel.read_with(cx, |panel, _| panel.toggle_machine(&toggled));
            });
        let reconnect = matches!(machine.connection, Connection::Offline(_)).then(|| {
            let (shell, name) = (self.shell.clone(), name.clone());
            buttons::ghost_button(Button::new(SharedString::from(format!("reconnect-{name}"))), cx).label("Reconnect").xsmall().on_click(move |_, window, cx| {
                let _ = shell.update(cx, |s, cx| s.connect_machine(Some(&name), window, cx));
            })
        });
        let border = match self.numbered.is_some_and(|numbered| numbered.numbers(Some(&name))) {
            true => theme.ring,
            false => border,
        };
        let (shell, chosen, called, connected) = (self.shell.clone(), name.clone(), machine.label.clone(), machine.connection == Connection::Online);
        let test_machine = machine.test_machine;
        // As far from the last button at its end as above and below it, so that the row's
        // corners curve around the button's.
        let around_button = (MACHINE_HEIGHT - buttons::BUTTON_SIZE) / 2.;
        h_flex()
            .id(SharedString::from(format!("machine-{name}")))
            .h(MACHINE_HEIGHT)
            .flex_none()
            .mb(MACHINE_GAP)
            .pl(rows::INSET - MACHINE_BORDER)
            .pr(around_button - MACHINE_BORDER)
            .gap_1()
            .rounded(buttons::BUTTON_RADIUS + around_button)
            .border(MACHINE_BORDER)
            .border_color(border)
            .map(|row| match self.is_chosen(&Choice::Machine(name.clone())) {
                true => row.bg(theme.sidebar.blend(hover)),
                false => row.bg(theme.sidebar.blend(hover.opacity(0.5))).hover(|row| row.bg(theme.sidebar.blend(hover))),
            })
            .child(h_flex().flex_1().min_w_0().h_full().gap(rows::GAP).children(load).child(label))
            .children(reconnect)
            .children((self.lead != Some(name.as_str())).then(|| self.lead_button(machine, cx)))
            .child(open_button(SharedString::from(format!("open-on-{name}")), Some(name.clone()), &[], self.shell, cx))
            .test_support()
            .roomy_context_menu(move |menu, _, _| {
                let (editor, edited) = (shell.clone(), chosen.clone());
                let (leaver, left) = (shell.clone(), chosen.clone());
                let (switcher, switched) = (shell.clone(), chosen.clone());
                let (remover, removed) = (shell.clone(), chosen.clone());
                menu.item(menu_entry(format!("Edit {called}..."), AssetIcon::SquarePen).on_click(move |_, window, cx| {
                    let _ = editor.update(cx, |s, cx| s.start_edit_flow(&edited, window, cx));
                }))
                .when(connected, |menu| {
                    menu.item(menu_entry(format!("Disconnect {called}"), AssetIcon::Unplug).on_click(move |_, window, cx| {
                        let _ = leaver.update(cx, |s, cx| s.disconnect_machine(&left, window, cx));
                    }))
                })
                .when_some(test_machine, |menu, is_one| {
                    menu.item(menu_entry(test_machine_label(is_one), AssetIcon::FlaskConical).on_click(move |_, _, cx| {
                        let _ = switcher.update(cx, |s, cx| s.set_test_machine(Some(&switched), !is_one, cx));
                    }))
                })
                .item(menu_entry(format!("Remove {called}"), AssetIcon::Trash).on_click(move |_, window, cx| {
                    let _ = remover.update(cx, |s, cx| s.remove_machine(&removed, window, cx));
                }))
            })
            .into_any_element()
    }

    /// The button that shows the Lead of `machine`: a golden crown, or a green flask on a test
    /// machine, filled as the dot of the Lead's thread that tells the most.
    fn lead_button(&self, machine: &Machine, cx: &App) -> impl IntoElement {
        let (id, mark, machine, shell) = (SharedString::from(format!("lead-of-{}", machine.name)), machine.lead, Some(machine.name.clone()), self.shell.clone());
        let state = self.threads.read(cx).lead_state(&machine, cx);
        let tooltip = match state.and_then(DotState::word) {
            Some(word) => format!("Show Lead · {word}"),
            None => "Show Lead".to_owned(),
        };
        buttons::drawn_button(id, lead_mark(mark, state, LEAD_MARK_SIZE, &Palette::of(cx)), tooltip, cx).on_click(move |_, window, cx| {
            let _ = shell.update(cx, |s, cx| s.show_lead(machine.as_deref(), window, cx));
        })
    }
}

/// `holder` as the element the projects of `machine` are in, which a dragged one stays within.
fn project_list(machine: Option<&str>, holder: Div) -> Stateful<Div> {
    let id: SharedString = format!("project-list-{}", machine.unwrap_or_default()).into();
    sliding::confine(holder.id(id), ProjectList(machine.map(str::to_string)), px(0.))
}

/// What a machine's row says of `connection` when hovered, and the line under it in place
/// of the projects not known.
fn connection_state(connection: &Connection) -> &'static str {
    match connection {
        Connection::Idle => "Not connected",
        Connection::Connecting => "Connecting…",
        Connection::Online => "Online",
        Connection::Offline(_) => "Offline",
    }
}
