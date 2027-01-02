//! Pick a machine and an open project together, before the first message.
use std::collections::HashSet;

use code_code_core::Ide;
use code_code_core::ide::ProjectRef;
use code_code_core::plugin::remote::this_computer;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::base::{Popover, PopoverState};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use loft_protocol::ThreadId;

use crate::shell::Shell;
use crate::theme;
use crate::ui::{popup, tree_row};

const WIDTH: Pixels = px(380.);

fn machine_label(ide: &Ide, machine: Option<&str>) -> String {
    let Some(name) = machine else {
        return this_computer();
    };
    ide.machine(name).and_then(|remote| remote.computer()).unwrap_or_else(|| name.to_owned())
}

struct Choice {
    index: usize,
    target: ProjectRef,
    label: String,
}

struct Machine {
    route: Option<String>,
    projects: Vec<Choice>,
}

impl Machine {
    fn matching(&self, computer: &str, query: &str) -> impl Iterator<Item = &Choice> {
        let all = query.is_empty() || computer.to_lowercase().contains(query)
            || self.route.as_ref().is_some_and(|route| route.to_lowercase().contains(query));
        self.projects.iter().filter(move |project| all || project.label.to_lowercase().contains(query))
    }
}

/// Keep the current machine first and the Projects panel's order within each machine.
/// Equal paths on different machines are separate destinations.
fn groups(owner: &ProjectRef, projects: impl Iterator<Item = (ProjectRef, String)>) -> Vec<Machine> {
    let mut groups = vec![Machine { route: owner.machine.clone(), projects: Vec::new() }];
    for (index, (target, label)) in projects.enumerate() {
        let group = groups.iter().position(|group| group.route == target.machine).unwrap_or_else(|| {
            groups.push(Machine { route: target.machine.clone(), projects: Vec::new() });
            groups.len() - 1
        });
        groups[group].projects.push(Choice { index, target, label });
    }
    for group in &mut groups {
        let mut counts = std::collections::HashMap::new();
        for choice in &group.projects {
            *counts.entry(choice.label.clone()).or_insert(0) += 1;
        }
        for choice in &mut group.projects {
            if counts[&choice.label] > 1 {
                choice.label = format!("{} · {}", choice.label, choice.target.path.display());
            }
        }
    }
    groups
}

fn trigger(open: bool, machine: String, name: String, tip: String, cx: &App) -> AnyElement {
    let arrow = match open {
        true => IconName::ChevronUp,
        false => IconName::ChevronDown,
    };
    Button::new("thread-project")
        .ghost()
        .w_full().h(px(34.)).px_3()
        .rounded(px(8.)).border_1().border_color(cx.theme().border)
        .bg(cx.theme().background).text_color(cx.theme().foreground)
        .accessibility_label(format!("Change machine and project, {machine}, {name}"))
        .tooltip(tip)
        .icon(AssetIcon::Monitor)
        .child(div().min_w_0().truncate().font_weight(FontWeight::BOLD).child(machine))
        .child(div().flex_none().w_px().h(px(16.)).mx_1().bg(cx.theme().border))
        .child(Icon::new(IconName::Folder).small().flex_none())
        .child(div().flex_1().min_w_0().truncate().child(name))
        .child(Icon::new(arrow).small().flex_none())
        .into_any_element()
}

pub(super) fn picker(shell: &WeakEntity<Shell>, owner: &ProjectRef, id: &ThreadId, cx: &App) -> AnyElement {
    let Some(live) = shell.upgrade() else {
        return div().into_any_element();
    };
    let engine = live.read(cx).ide().clone();
    let ide = engine.read();
    let Ok(ix) = ide.index_of(owner) else {
        return div().into_any_element();
    };
    let name = ide.projects()[ix].name().to_owned();
    let computer = machine_label(&ide, owner.machine.as_deref());
    let machine = owner.machine.clone().unwrap_or_else(|| computer.clone());
    let tip = format!("{computer} · {}", owner.path.display());
    drop(ide);
    let (shell, owner, id) = (shell.clone(), owner.clone(), id.clone());
    Popover::new(SharedString::from(format!("thread-project-menu-{id}")))
        .w(WIDTH)
        .max_w_full()
        .anchor(Anchor::TopCenter)
        .offset(px(6.))
        .trigger_with(move |open, _, cx| trigger(open, machine, name, tip, cx))
        .content(move |_, window, cx| {
            let popover = cx.entity();
            window.use_keyed_state(("project-list", popover.entity_id()), cx, |window, cx| {
                ProjectList::new(shell, owner, id, popover, &engine.read(), window, cx)
            })
        })
        .into_any_element()
}

/// Lives only while the menu is open. Searching reveals matches without losing
/// the user's folded groups when they clear the query.
struct ProjectList {
    shell: WeakEntity<Shell>,
    owner: ProjectRef,
    id: ThreadId,
    popover: Entity<PopoverState>,
    machines: Vec<(Machine, String)>,
    search: Entity<InputState>,
    _changed: Subscription,
    collapsed: HashSet<usize>,
    search_collapsed: HashSet<usize>,
    scroll: ScrollHandle,
    cursor: Option<usize>,
}

impl ProjectList {
    fn new(
        shell: WeakEntity<Shell>, owner: ProjectRef, id: ThreadId, popover: Entity<PopoverState>,
        ide: &Ide, window: &mut Window, cx: &mut Context<Self>,
    ) -> Self {
        let projects = ide.projects().iter().filter(|project| project.tests_of().is_none()).map(|project| (project.reference(), project.name().to_owned()));
        let machines = groups(&owner, projects).into_iter().map(|group| {
            let computer = machine_label(ide, group.route.as_deref());
            (group, computer)
        }).collect();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search machines or projects…"));
        let changed = cx.subscribe(&search, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.search_collapsed.clear();
                this.cursor = (!input.read(cx).value().trim().is_empty()).then_some(0);
                this.scroll.scroll_to_item(0);
                cx.notify();
            }
        });
        let focus = search.focus_handle(cx);
        window.defer(cx, move |window, cx| focus.focus(window, cx));
        Self {
            shell, owner, id, popover, machines, search, _changed: changed,
            collapsed: HashSet::new(), search_collapsed: HashSet::new(),
            scroll: ScrollHandle::new(), cursor: None,
        }
    }

    fn choose(&self, target: &ProjectRef, window: &mut Window, cx: &mut Context<Self>) {
        self.popover.update(cx, |popover, cx| popover.dismiss(window, cx));
        let _ = self.shell.update(cx, |shell, cx| shell.change_thread_project(&self.owner, &self.id, target, cx));
    }

    fn heading(&self, index: usize, searching: bool, folded: bool, cx: &Context<Self>) -> AnyElement {
        let (machine, computer) = &self.machines[index];
        let name = machine.route.as_ref().unwrap_or(computer);
        h_flex()
            .id(("thread-project-machine", index)).test_support()
            .role(Role::Button).aria_label(name.clone()).aria_expanded(!folded)
            .h(px(34.)).flex_none().px_2().gap_2().rounded(px(6.)).text_base()
            .cursor_pointer().hover(|row| row.bg(cx.theme().secondary_hover))
            .child(Icon::new(tree_row::chevron_icon(!folded)).xsmall().flex_none())
            .child(Icon::new(AssetIcon::Monitor).small().flex_none())
            .child(div().min_w_0().truncate().font_weight(FontWeight::BOLD).child(name.clone()))
            .when(name != computer, |row| row.child(
                div().min_w_0().truncate().text_sm().text_color(cx.theme().muted_foreground).child(computer.clone())
            ))
            .on_click(cx.listener(move |this, _, _, cx| {
                let groups = match searching {
                    true => &mut this.search_collapsed,
                    false => &mut this.collapsed,
                };
                if !groups.remove(&index) {
                    groups.insert(index);
                }
                this.cursor = None;
                cx.notify();
            }))
            .into_any_element()
    }

    fn project(&self, choice: &Choice, highlighted: bool, cx: &Context<Self>) -> AnyElement {
        let target = choice.target.clone();
        let selected = target == self.owner;
        let accent: Hsla = rgb(theme::CHOSEN).into();
        let path = target.path.display().to_string();
        let hover = match selected {
            true => accent.opacity(0.25),
            false => cx.theme().secondary_hover,
        };
        h_flex()
            .id(("thread-project-option", choice.index)).test_support()
            .role(Role::ListBoxOption).aria_label(choice.label.clone()).aria_selected(selected)
            .flex_none().h(px(29.)).ml_8().px_3().gap_2().rounded(px(7.))
            .cursor_pointer()
            .when(selected, |row| row.bg(rgb(theme::CHOSEN_BACKGROUND)).font_weight(FontWeight::BOLD))
            .when(highlighted, |row| row.bg(hover))
            .hover(|row| row.bg(hover))
            .child(Icon::new(IconName::Folder).small().flex_none().when(selected, |icon| icon.text_color(accent)))
            .child(div().min_w_0().flex_1().truncate().child(choice.label.clone()))
            .when(selected, |row| row.child(Icon::new(IconName::Check).small().flex_none().text_color(accent)))
            .tooltip(move |window, cx| Tooltip::new(path.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, window, cx| this.choose(&target, window, cx)))
            .into_any_element()
    }
}

impl Render for ProjectList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let searching = !query.is_empty();
        let collapsed = match searching {
            true => &self.search_collapsed,
            false => &self.collapsed,
        };
        let mut rows = Vec::new();
        let mut options = Vec::new();
        for (index, (machine, computer)) in self.machines.iter().enumerate() {
            let mut projects = machine.matching(computer, &query).peekable();
            if projects.peek().is_none() {
                continue;
            }
            if !rows.is_empty() {
                rows.push(div().flex_none().h_px().mx_2().my_1p5().bg(cx.theme().border).into_any_element());
            }
            let folded = collapsed.contains(&index);
            rows.push(self.heading(index, searching, folded, cx));
            if !folded {
                for project in projects {
                    let highlighted = self.cursor == Some(options.len());
                    options.push((rows.len(), project.target.clone()));
                    rows.push(self.project(project, highlighted, cx));
                }
            }
        }
        if rows.is_empty() {
            rows.push(div().id("thread-project-empty").test_support().p_3().text_center()
                .text_color(cx.theme().muted_foreground).child("No projects found").into_any_element());
        }
        let viewport = window.viewport_size();
        popup::frame("thread-project-list", cx)
            .w(WIDTH.min(viewport.width - px(16.))).p_2().text_color(cx.theme().foreground).text_sm()
            .child(div().flex_none().mx_2().pb_1().mb_1().border_b_1().border_color(cx.theme().border)
                .child(Input::new(&self.search).appearance(false).cleanable(true).p_0()
                    .prefix(Icon::new(IconName::Search).small())))
            .child(div().relative().child(
                v_flex().id("thread-project-scroll").max_h(px(460.).min(viewport.height * 0.45))
                    .overflow_y_scroll().track_scroll(&self.scroll).children(rows)
            ).child(Scrollbar::vertical(&self.scroll)))
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let last = options.len().saturating_sub(1);
                match event.keystroke.key.as_str() {
                    "escape" => this.popover.update(cx, |popover, cx| popover.dismiss(window, cx)),
                    "enter" => {
                        if let Some((_, target)) = this.cursor.and_then(|index| options.get(index)) {
                            this.choose(target, window, cx);
                        }
                    }
                    "up" | "down" if !options.is_empty() => {
                        let next = match event.keystroke.key.as_str() {
                            "up" => this.cursor.map_or(last, |i| i.saturating_sub(1)),
                            _ => this.cursor.map_or(0, |i| (i + 1).min(last)),
                        };
                        this.cursor = Some(next);
                        this.scroll.scroll_to_item(options[next].0);
                        cx.notify();
                    }
                    _ => return,
                }
                cx.stop_propagation();
                window.prevent_default();
            }))
    }
}

impl Shell {
    fn change_thread_project(&mut self, owner: &ProjectRef, id: &ThreadId, target: &ProjectRef, cx: &mut Context<Self>) {
        let panel = self.chat.read(cx);
        if owner == target || !panel.is_visible() || !panel.shows_thread(owner, id, cx) {
            return;
        }
        let chat = &panel.chats[owner];
        if !chat.store.read(cx).listed_threads().any(|thread| &thread.id == id && !thread.is_started()) {
            return;
        }
        let source = chat.view.downgrade();
        // Open the target through its own host and normal workspace configuration.
        let result = self.ide.update(|ide| ide.index_of(target).and_then(|ix| ide.show_chat(Some(ix), None)));
        match result {
            Ok(()) => self.chat.update(cx, |panel, _| panel.new_when_shown(target.clone(), Some((source, id.clone())))),
            Err(error) => self.show_error("Could not change project", &format!("{error:#}"), cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ProjectRef, groups};

    #[test]
    fn the_same_project_path_can_be_picked_on_another_machine() {
        let local = ProjectRef { machine: None, path: "/src/app".into() };
        let other = ProjectRef { machine: None, path: "/other/app".into() };
        let remote = ProjectRef { machine: Some("office/build".into()), path: local.path.clone() };
        let projects = [local.clone(), remote.clone(), other].into_iter().map(|project| (project, "app".to_owned()));
        let groups = groups(&remote, projects);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].projects[0].target, remote);
        assert_eq!(groups[0].projects[0].label, "app");
        assert_eq!(groups[0].matching("user@Box", "office").count(), 1);
        assert_eq!(groups[0].matching("user@Box", "@box").count(), 1);
        assert_eq!(groups[0].matching("user@Box", "unknown").count(), 0);
        assert_eq!(groups[1].projects[0].target, local);
        assert_eq!(groups[1].projects[0].label, "app · /src/app");
        assert_eq!(groups[1].projects[1].label, "app · /other/app");
    }
}
