//! The tree of the Projects panel: the levels of the machines, each with its projects
//! and the machines it added, and the row of a machine.

use std::rc::Rc;

use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::super::Shell;
use super::ProjectsPanel;
use super::open::open_button;
use super::rows::{self, ProjectList, Row};
use code_code_core::plugin::remote::{Connection, reached_through};
use code_code_core::state::{ProjectsView, is_under};

use crate::theme;
use crate::ui::{buttons, sliding, tree_row};

/// The height of a machine's row.
const MACHINE_HEIGHT: Pixels = px(34.);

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
}

/// What the tree of the list is drawn from.
pub(super) struct Tree<'a> {
    pub(super) view: &'a ProjectsView,
    pub(super) machines: &'a [Machine],
    /// The machine whose Lead the Lead panel shows, the root; `None` for this one.
    pub(super) lead: Option<&'a str>,
    pub(super) shell: &'a WeakEntity<Shell>,
    pub(super) panel: WeakEntity<ProjectsPanel>,
}

impl Tree<'_> {
    /// Add to `items` the level of `machine` (`None` for this one): its projects among
    /// `shown`, then the machines it added, each followed by its own level while expanded
    /// (or while searching finds projects in it), drawn further in, with a line down from
    /// the machine's icon beside it.
    pub(super) fn add_level(&self, machine: Option<&str>, shown: Vec<Row>, items: &mut Vec<AnyElement>, cx: &App) {
        let searching = !self.view.search.trim().is_empty();
        let (own, mut rest): (Vec<Row>, Vec<Row>) = shown.into_iter().partition(|row| row.machine.as_deref() == machine);
        let mut added = Vec::new();
        for entry in self.machines.iter().filter(|entry| reached_through(&entry.name) == machine) {
            let (inside, others): (Vec<Row>, Vec<Row>) = std::mem::take(&mut rest).into_iter().partition(|row| is_under(row.machine.as_deref(), Some(&entry.name)));
            rest = others;
            if !searching || !inside.is_empty() {
                added.push((entry, inside));
            }
        }
        if own.is_empty() && !searching {
            let muted = cx.theme().muted_foreground;
            items.push(div().pl(rows::INSET).py_1().text_sm().text_color(muted).child("No projects open").into_any_element());
        } else if !own.is_empty() {
            let list = ProjectList(machine.map(str::to_string));
            let order: Rc<[usize]> = own.iter().map(|row| row.ix).collect();
            let rows: Vec<AnyElement> = own.into_iter().enumerate().map(|(position, row)| rows::project_row(row, position, &list, &order, self.shell, cx)).collect();
            let id: SharedString = format!("project-list-{}", machine.unwrap_or_default()).into();
            items.push(sliding::confine(v_flex().id(id), list, px(0.)).children(rows).into_any_element());
        }
        for (entry, inside) in added {
            let expanded = searching || self.view.is_expanded(&entry.name);
            items.push(self.machine_row(entry, expanded, cx));
            if expanded {
                let mut level = Vec::new();
                self.add_level(Some(&entry.name), inside, &mut level, cx);
                items.push(branch(level, cx));
            }
        }
    }

    /// The row of `machine`, drawn as a band unlike a project's row: the computer it is,
    /// lined up with the projects' tiles, a green dot while this engine reaches it, its
    /// name, a warning when its code-code speaks another protocol, and through which
    /// machine it is reached, when it is not the root (hovered, it says how this engine
    /// reaches it, or the warning in full); then a button that connects
    /// again once it is offline, the buttons that show its Lead, unless the Lead panel
    /// shows it, and open a project on it, and last the chevron saying whether it is
    /// expanded (`expanded`). Clicked, it expands or collapses. Right-clicked, the row of a
    /// machine added here removes it.
    fn machine_row(&self, machine: &Machine, expanded: bool, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted, hover, border) = (theme.foreground, theme.muted_foreground, theme.list_hover, theme.border);
        let state: SharedString = machine.mismatch.clone().map_or_else(|| connection_state(&machine.connection).into(), SharedString::from);
        let warning = machine.mismatch.is_some().then(|| div().flex_none().text_xs().text_color(theme.warning).child("Other version"));
        let name_color = match machine.connection {
            Connection::Offline(_) => muted,
            _ => fg,
        };
        let online = matches!(machine.connection, Connection::Online).then(|| div().size(px(6.)).flex_none().rounded_full().bg(rgb(theme::RUNNING)));
        let via = reached_through(&machine.name).filter(|through| Some(*through) != self.lead).map(|through| format!("via {through}"));
        let name = machine.name.clone();
        let (panel, toggled) = (self.panel.clone(), name.clone());
        let toggle = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            let _ = panel.read_with(cx, |panel, cx| panel.toggle_machine(&toggled, cx));
        };
        let label = h_flex()
            .id(SharedString::from(format!("expand-{name}")))
            .flex_1()
            .min_w_0()
            .h_full()
            .gap(rows::GAP)
            .cursor_pointer()
            .child(div().w(rows::TILE_SIZE).flex_none().flex().justify_center().child(Icon::new(AssetIcon::Monitor).with_size(rows::TILE_ICON_SIZE).text_color(name_color)))
            .child(
                h_flex()
                    .flex_none()
                    .gap_1p5()
                    .children(online)
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(name_color).child(machine.label.clone())),
            )
            .children(warning)
            .child(div().flex_1().min_w_0().truncate().text_sm().text_color(muted).children(via))
            .tooltip(move |window, cx| Tooltip::new(state.clone()).build(window, cx))
            .on_click(toggle.clone());
        let reconnect = matches!(machine.connection, Connection::Offline(_)).then(|| {
            let (shell, name) = (self.shell.clone(), name.clone());
            buttons::ghost_button(Button::new(SharedString::from(format!("reconnect-{name}"))), cx).label("Reconnect").xsmall().on_click(move |_, window, cx| {
                let _ = shell.update(cx, |s, cx| s.connect_machine(Some(&name), window, cx));
            })
        });
        let chevron = buttons::icon_button(SharedString::from(format!("chevron-{name}")), tree_row::chevron_icon(expanded), "Expand or Collapse", cx).on_click(toggle);
        let removable = reached_through(&name).is_none().then(|| (name.clone(), machine.label.clone()));
        let remover = self.shell.clone();
        h_flex()
            .id(SharedString::from(format!("machine-{name}")))
            .h(MACHINE_HEIGHT)
            .flex_none()
            .mt_2()
            .mb_0p5()
            .pl(rows::INSET)
            .pr_1()
            .gap_1()
            .rounded(px(8.))
            .border_1()
            .border_color(border)
            .bg(theme.sidebar.blend(hover.opacity(0.5)))
            .hover(|row| row.bg(theme.sidebar.blend(hover)))
            .child(label)
            .children(reconnect)
            .children((self.lead != Some(name.as_str())).then(|| lead_button(SharedString::from(format!("lead-of-{name}")), Some(name.clone()), self.shell, cx)))
            .child(open_button(SharedString::from(format!("open-on-{name}")), Some(name.clone()), &[], self.shell, cx))
            .child(chevron)
            .map(|row| match removable {
                Some((name, label)) => row
                    .context_menu(move |menu, _, _| {
                        let (shell, name) = (remover.clone(), name.clone());
                        menu.item(PopupMenuItem::new(format!("Remove {label}")).on_click(move |_, window, cx| {
                            let _ = shell.update(cx, |s, cx| s.remove_machine(&name, window, cx));
                        }))
                    })
                    .into_any_element(),
                None => row.into_any_element(),
            })
    }
}

/// The rows of a machine's `level`, under the machine's row: further in, with a line
/// beside them down from the middle of the machine's icon.
fn branch(level: Vec<AnyElement>, cx: &App) -> AnyElement {
    v_flex().ml(rows::INSET + rows::TILE_SIZE / 2.).pl(px(8.)).border_l_1().border_color(cx.theme().border).children(level).into_any_element()
}

/// What a machine's row says of `connection` when hovered.
fn connection_state(connection: &Connection) -> &'static str {
    match connection {
        Connection::Idle => "Not connected",
        Connection::Connecting => "Connecting",
        Connection::Online => "Online",
        Connection::Offline(_) => "Offline",
    }
}

/// The button that shows the Lead of `machine` (`None` for this one).
fn lead_button(id: impl Into<ElementId>, machine: Option<String>, shell: &WeakEntity<Shell>, cx: &App) -> impl IntoElement {
    let shell = shell.clone();
    buttons::icon_button(id, AssetIcon::Crown, "Show Lead", cx).on_click(move |_, window, cx| {
        let _ = shell.update(cx, |s, cx| s.show_lead(machine.as_deref(), window, cx));
    })
}
