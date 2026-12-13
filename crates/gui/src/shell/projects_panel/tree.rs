//! The tree of the Projects panel: the levels of the machines, each with its projects
//! and the machines it added, and the row of a machine.

use std::rc::Rc;

use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::super::Shell;
use super::ProjectsPanel;
use super::guides::{self, Guide};
use super::open::open_button;
use super::rows::{self, ProjectList, Row};
use code_code_core::plugin::remote::{Connection, reached_through};
use code_code_core::state::{ProjectsView, is_under};

use crate::theme;
use crate::ui::{buttons, icons, sliding, tree_row};

/// A machine added, here or by a machine added, as the panel shows it.
pub(super) struct Machine {
    /// Its name ([`RemoteMachine::name`](code_code_core::plugin::remote::RemoteMachine::name)).
    pub(super) name: String,
    /// What the panel calls it ([`MachineEntry::label`](code_code_core::ide::MachineEntry::label)).
    pub(super) label: String,
    pub(super) connection: Connection,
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
    /// `shown`, then the machines it added, each with its own level under it while
    /// expanded (or while searching finds projects in it). The rows of a machine's level
    /// carry `guides`, those of the levels around it, then their own branch; the rows of
    /// the root level (`guides` `None`) carry none.
    pub(super) fn add_level(&self, machine: Option<&str>, guides: Option<&[Guide]>, shown: Vec<Row>, items: &mut Vec<AnyElement>, cx: &App) {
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
        let empty = own.is_empty() && !searching;
        let count = own.len() + usize::from(empty) + added.len();
        let guides_of = |position: usize| guides::branch(guides, position + 1 == count);
        if empty {
            let row_guides = guides_of(0);
            let muted = cx.theme().muted_foreground;
            let message = div().relative().pl(guides::indent(row_guides.len()) + px(4.)).py_1().text_xs().text_color(muted).children(guides::lines(&row_guides, cx)).child("No projects open");
            items.push(message.into_any_element());
        } else if !own.is_empty() {
            let list = ProjectList(machine.map(str::to_string));
            let order: Rc<[usize]> = own.iter().map(|row| row.ix).collect();
            let rows: Vec<AnyElement> = own.into_iter().enumerate().map(|(position, row)| rows::project_row(row, position, &guides_of(position), &list, &order, self.shell, cx)).collect();
            let id: SharedString = format!("project-list-{}", machine.unwrap_or_default()).into();
            items.push(sliding::confine(v_flex().id(id), list, px(0.)).children(rows).into_any_element());
        }
        let first = count - added.len();
        for (offset, (entry, inside)) in added.into_iter().enumerate() {
            let row_guides = guides_of(first + offset);
            let expanded = searching || self.view.is_expanded(&entry.name);
            items.push(self.machine_row(entry, &row_guides, expanded, cx));
            if expanded {
                let around: Vec<Guide> = row_guides.iter().map(|guide| guide.below()).collect();
                self.add_level(Some(&entry.name), Some(&around), inside, items, cx);
            }
        }
    }

    /// The row of `machine`, with the tree's `guides` beside it, drawn as a project's: the
    /// remote mark in a ring where a project has its avatar, the computer it is with a chevron saying whether it is expanded
    /// (`expanded`), and under it the machine and how it is reached; then the buttons that
    /// show its Lead, unless the Lead panel shows it, and open a project on it, last so
    /// that it stays put. Clicked, it expands or collapses. Right-clicked, the row of a
    /// machine added here removes it.
    fn machine_row(&self, machine: &Machine, guides: &[Guide], expanded: bool, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let (muted, hover) = (theme.muted_foreground, theme.list_hover);
        let detail = match rows::reach(&machine.connection) {
            Some(reach) => format!("{} · {reach}", machine.name),
            None => machine.name.clone(),
        };
        let chevron = Icon::new(tree_row::chevron_icon(expanded)).xsmall().flex_none().text_color(muted);
        let accent: Hsla = rgb(theme::ACCENT).into();
        let avatar = rows::avatar(Icon::default().path(icons::REMOTE), accent).border_1().border_color(accent.opacity(0.45));
        let name = machine.name.clone();
        let (panel, toggled) = (self.panel.clone(), name.clone());
        let toggle = h_flex()
            .id(SharedString::from(format!("expand-{name}")))
            .flex_1()
            .min_w_0()
            .gap_2()
            .cursor_pointer()
            .child(avatar)
            .child(rows::title_column(machine.label.clone().into(), muted, Some(chevron), Some(detail.into()), muted))
            .on_click(move |_, _, cx| {
                let _ = panel.read_with(cx, |panel, cx| panel.toggle_machine(&toggled, cx));
            });
        let removable = reached_through(&name).is_none().then(|| (name.clone(), machine.label.clone()));
        let remover = self.shell.clone();
        h_flex()
            .id(SharedString::from(format!("machine-{name}")))
            .relative()
            .min_h(rows::MIN_HEIGHT)
            .pl(guides::indent(guides.len()))
            .pr_1()
            .py_1()
            .gap_1()
            .hover(|row| row.bg(hover))
            .children(guides::lines(guides, cx))
            .child(toggle)
            .children((self.lead != Some(name.as_str())).then(|| lead_button(SharedString::from(format!("lead-of-{name}")), Some(name.clone()), self.shell)))
            .child(open_button(SharedString::from(format!("open-on-{name}")), Some(name.clone()), &[], self.shell, cx))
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

/// The button that shows the Lead of `machine` (`None` for this one).
fn lead_button(id: impl Into<ElementId>, machine: Option<String>, shell: &WeakEntity<Shell>) -> impl IntoElement {
    let shell = shell.clone();
    buttons::icon_button(id, AssetIcon::Crown, "Show Lead").on_click(move |_, window, cx| {
        let _ = shell.update(cx, |s, cx| s.show_lead(machine.as_deref(), window, cx));
    })
}
