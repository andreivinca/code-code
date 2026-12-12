//! The Projects panel: the list of open projects on the left of the window, grouped by
//! the machine they run on. Its machine menu picks whose projects it shows: this
//! machine's, another machine's, all of them, or, following the Lead, what the
//! panel of the machine whose Lead shows would show: its projects and those of the
//! machines it added. Each machine's bar shows that machine's Lead.

use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::resizable::{HandleEdge, resize_handle};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::Shell;
use code_code_core::plugin::FOLDER_KIND;
use code_code_core::plugin::remote::{Connection, reached_through, this_computer};
use code_code_core::state::{ProjectsFilter, ProjectsView, SharedState};
use code_code_core::workspace::RunState;

use crate::theme;
use crate::ui::{buttons, icons, sliding, tabs};

/// The list of projects on the left. Shared by every workspace, which places it in its layout.
pub struct ProjectsPanel {
    shell: WeakEntity<Shell>,
    state: SharedState,
    width: Pixels,
    /// What the list is narrowed to: text in a project's name, path, branch or machine.
    search: Entity<InputState>,
    _search_changed: Subscription,
}

const MIN_PANEL_WIDTH: Pixels = px(140.);
const MAX_PANEL_WIDTH: Pixels = px(600.);

impl ProjectsPanel {
    /// The panel at the width it had last time.
    pub(super) fn new(shell: WeakEntity<Shell>, state: SharedState, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let width = state.borrow().projects_width.map(px).unwrap_or(px(220.)).clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search projects"));
        let search_changed = cx.subscribe(&search, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let text = input.read(cx).value().to_string();
                this.change_view(|view| view.search = text, cx);
            }
        });
        Self { shell, state, width, search, _search_changed: search_changed }
    }

    pub fn width(&self) -> Pixels {
        self.width
    }

    /// Whether the panel is shown.
    pub fn is_visible(&self) -> bool {
        !self.state.borrow().projects_hidden
    }

    /// Show the panel, or hide it; saved with the next state write.
    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        let mut state = self.state.borrow_mut();
        state.projects_hidden = !state.projects_hidden;
        cx.notify();
    }

    /// How the list is shown now.
    fn view(&self) -> ProjectsView {
        let state = self.state.borrow();
        ProjectsView { filter: state.projects_filter.clone(), search: state.projects_search.clone() }
    }

    /// Show the list as `change` makes of how it is shown now; the engine says when it changed.
    fn change_view(&self, change: impl FnOnce(&mut ProjectsView), cx: &App) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let mut view = self.view();
        change(&mut view);
        shell.read(cx).ide().update(|ide| ide.set_projects_view(view));
    }

    /// Every project of the list, in its order.
    fn rows(&self, cx: &App) -> Vec<Row> {
        let Some(shell) = self.shell.upgrade() else {
            return Vec::new();
        };
        let ide = shell.read(cx).ide().read();
        ide.projects()
            .iter()
            .enumerate()
            .map(|(ix, p)| {
                let handle = p.handle(ide.frontend());
                let workspace = handle.as_ref().map(|w| w.read());
                Row {
                    ix,
                    name: p.name().to_string().into(),
                    kind: p.kind().to_string(),
                    detail: detail(p.detail(), p.remote().map(|remote| (remote.location(), remote.connection()))).into(),
                    branch: p.detail().to_string(),
                    path: p.path().to_path_buf(),
                    active: ide.active() == Some(ix),
                    run_state: workspace.as_ref().map(|w| w.run_state()),
                    dirty: workspace.is_some_and(|w| w.dirty_count() > 0),
                    machine: p.remote().map(|remote| remote.location()),
                }
            })
            .collect()
    }

    /// The machines added here, in the order they were added, then those they added.
    fn machines(&self, cx: &App) -> Vec<Machine> {
        let Some(shell) = self.shell.upgrade() else {
            return Vec::new();
        };
        let ide = shell.read(cx).ide().read();
        ide.machines().iter().map(|entry| Machine { name: entry.name(), label: entry.label(), connection: entry.machine().connection() }).collect()
    }

    /// The machine whose Lead the Lead panel shows; `None` for this one.
    fn lead_machine(&self, cx: &App) -> Option<String> {
        let shell = self.shell.upgrade()?;
        shell.read(cx).ide().read().lead_machine().map(|machine| machine.name())
    }

    /// The button that chooses which machine's projects the list shows, among `machines`,
    /// while the Lead panel shows the Lead of `lead`; its menu also removes the one shown.
    fn render_filter_button(&self, view: &ProjectsView, machines: &[Machine], lead: Option<&str>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let filter = view.filter.clone();
        let panel = cx.entity().downgrade();
        let shell = self.shell.clone();
        let tooltip = match &filter {
            None => "Show: All Projects".to_string(),
            Some(ProjectsFilter::ThisMachine) => "Show: This Machine".to_string(),
            Some(ProjectsFilter::Machine(name)) => format!("Show: {}", label_of(machines, name)),
            Some(ProjectsFilter::Lead) => format!("Show: The Lead's Machine ({})", lead.map_or_else(|| "This Machine".to_string(), |name| label_of(machines, name))),
        };
        let added_here: Vec<&Machine> = machines.iter().filter(|machine| reached_through(&machine.name).is_none()).collect();
        let can_follow = !added_here.is_empty();
        let choices: Vec<(Option<ProjectsFilter>, String)> = std::iter::once((Some(ProjectsFilter::ThisMachine), "This Machine".to_string()))
            .chain(added_here.iter().map(|machine| (Some(ProjectsFilter::Machine(machine.name.clone())), machine.label.clone())))
            .collect();
        let narrowed = matches!(filter, Some(ProjectsFilter::ThisMachine | ProjectsFilter::Machine(_)));
        let shown = match &filter {
            Some(ProjectsFilter::Machine(name)) => Some((name.clone(), label_of(machines, name))),
            _ => None,
        };
        buttons::icon_button("filter-projects", AssetIcon::ListFilter, tooltip).selected(narrowed).dropdown_menu(move |menu, _, _| {
            let pick = |menu: PopupMenu, choice: Option<ProjectsFilter>, label: String| {
                let (panel, checked) = (panel.clone(), choice == filter);
                menu.item(PopupMenuItem::new(label).checked(checked).on_click(move |_, _, cx| {
                    let choice = choice.clone();
                    let _ = panel.read_with(cx, |panel, cx| panel.change_view(|view| view.filter = choice, cx));
                }))
            };
            let mut menu = pick(menu, None, "All Projects".to_string());
            if can_follow {
                menu = pick(menu, Some(ProjectsFilter::Lead), "Follow the Lead".to_string());
            }
            let menu = menu.separator();
            let mut menu = choices.iter().cloned().fold(menu, |menu, (choice, label)| pick(menu, choice, label));
            if let Some((name, label)) = shown.clone() {
                let shell = shell.clone();
                menu = menu.separator().item(PopupMenuItem::new(format!("Remove {label}")).on_click(move |_, window, cx| {
                    let _ = shell.update(cx, |s, cx| s.remove_machine(&name, window, cx));
                }));
            }
            menu
        })
    }

    /// The panel's title, the machine whose projects it shows when it shows one other
    /// machine's (`lead`'s when it follows the Lead), and the button that opens a project.
    fn render_header(&self, view: &ProjectsView, machines: &[Machine], lead: Option<&str>, cx: &mut Context<Self>) -> Div {
        let shell = self.shell.clone();
        let shown = match &view.filter {
            Some(ProjectsFilter::Machine(name)) => Some(name.as_str()),
            Some(ProjectsFilter::Lead) => lead,
            _ => None,
        };
        let machine_shown = shown.and_then(|name| machines.iter().find(|machine| machine.name == name)).map(|machine| (machine.name.clone(), machine.label.clone()));
        let muted = cx.theme().muted_foreground;
        h_flex()
            .h(tabs::STRIP_HEIGHT)
            .flex_none()
            .pl_4()
            .pr_2()
            .gap_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .text_sm()
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Projects"))
                    .children(machine_shown.clone().map(|(_, label)| div().min_w_0().truncate().text_xs().text_color(muted).child(label))),
            )
            .child({
                let open_commands = shell.upgrade().map(|s| s.read(cx).open_commands()).unwrap_or_default();
                buttons::icon_button("add-project", IconName::Plus, "Add Project").dropdown_menu(move |mut menu, _, _| {
                    if let Some((name, label)) = machine_shown.clone() {
                        let shell = shell.clone();
                        menu = menu.item(PopupMenuItem::new(format!("Open Project on {label}...")).on_click(move |_, window, cx| {
                            let _ = shell.update(cx, |s, cx| s.start_open_flow(&name, window, cx));
                        }));
                    } else {
                        for &label in open_commands.iter() {
                            let shell = shell.clone();
                            menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| prompt_open(shell.clone(), label, false, window, cx)));
                        }
                        let opener = shell.clone();
                        menu = menu.item(PopupMenuItem::new("Open Folder...").on_click(move |_, window, cx| prompt_open(opener.clone(), "Open Folder...", true, window, cx)));
                    }
                    menu
                })
            })
    }
}

/// A machine added, here or by a machine added, as the panel shows it.
struct Machine {
    /// Its name ([`RemoteMachine::name`](code_code_core::plugin::remote::RemoteMachine::name)).
    name: String,
    /// What the panel calls it ([`MachineEntry::label`](code_code_core::ide::MachineEntry::label)).
    label: String,
    connection: Connection,
}

/// What the panel calls the machine `name`, among `machines`.
fn label_of(machines: &[Machine], name: &str) -> String {
    machines.iter().find(|machine| machine.name == name).map_or_else(|| name.to_string(), |machine| machine.label.clone())
}

/// Dragged while resizing the Projects panel.
struct ResizePanel;

impl Render for ResizePanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// A list of projects whose rows are reordered by dragging: the projects of one machine
/// (`None` for this one).
#[derive(Clone, PartialEq)]
struct ProjectList(Option<String>);

struct Row {
    /// Its index in the engine's list.
    ix: usize,
    name: SharedString,
    /// The kind of project: a plugin's, or a folder.
    kind: String,
    detail: SharedString,
    /// The git branch, or the plugin's detail.
    branch: String,
    path: PathBuf,
    active: bool,
    run_state: Option<RunState>,
    dirty: bool,
    /// The machine the project runs on; `None` for this one.
    machine: Option<String>,
}

impl Render for ProjectsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let background = cx.theme().sidebar;
        let view = self.view();
        // An agent may have changed the search.
        if self.search.read(cx).value() != view.search {
            self.search.update(cx, |search, cx| search.set_value(view.search.clone(), window, cx));
        }
        let rows = self.rows(cx);
        let machines = self.machines(cx);
        let lead = self.lead_machine(cx);
        let header = self.render_header(&view, &machines, lead.as_deref(), cx);
        let filter_button = self.render_filter_button(&view, &machines, lead.as_deref(), cx);
        let searching = !view.search.trim().is_empty();
        let mut shown: Vec<Row> = rows.into_iter().filter(|row| view.shows(&row.name, &row.path, &row.branch, row.machine.as_deref(), lead.as_deref())).collect();
        let seen_from = match view.filter {
            Some(ProjectsFilter::Lead) => lead.as_deref(),
            _ => None,
        };
        let own = seen_from.and_then(|name| machines.iter().find(|machine| machine.name == name));
        let groups: Vec<(Option<&Machine>, Vec<Row>)> = std::iter::once(own)
            .chain(machines.iter().filter(|machine| reached_through(&machine.name) == seen_from).map(Some))
            .filter(|machine| view.picks(machine.map(|machine| machine.name.as_str()), lead.as_deref()))
            .map(|machine| {
                let name = machine.map(|machine| machine.name.clone());
                let (on_it, rest) = std::mem::take(&mut shown).into_iter().partition(|row| row.machine == name);
                shown = rest;
                (machine, on_it)
            })
            .filter(|(_, rows)| !searching || !rows.is_empty())
            .collect();
        let muted = cx.theme().muted_foreground;
        let nothing = (searching && groups.is_empty()).then(|| div().px_3().py_2().text_xs().text_color(muted).child("No projects match"));
        let items: Vec<AnyElement> = groups
            .into_iter()
            .enumerate()
            .map(|(group, (machine, rows))| {
                let name = machine.map(|machine| machine.name.clone());
                let list = ProjectList(name.clone());
                let order: Rc<[usize]> = rows.iter().map(|row| row.ix).collect();
                let empty = rows.is_empty().then(|| div().px_3().py_1().text_xs().text_color(muted).child("No projects open"));
                let rows: Vec<AnyElement> = rows
                    .into_iter()
                    .enumerate()
                    .map(|(position, row)| project_row(row, position, &list, &order, &self.shell, cx))
                    .collect();
                v_flex()
                    .child(group_header(group, machine, lead == name, &self.shell, cx))
                    .child(sliding::confine(v_flex().id(("project-list", group)), list, px(0.)).children(rows))
                    .children(empty)
                    .into_any_element()
            })
            .collect();

        v_flex()
            .id("projects-panel")
            .relative()
            .w(self.width)
            .h_full()
            .flex_none()
            .bg(background)
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<ResizePanel>, _, cx| {
                this.width = (e.event.position.x - e.bounds.left()).clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
                // Saved with the next state write (switching projects, opening files, closing).
                this.state.borrow_mut().projects_width = Some(f32::from(this.width));
                cx.notify();
            }))
            .child(header)
            .child(
                h_flex()
                    .flex_none()
                    .h(tabs::STRIP_HEIGHT)
                    .pr_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(Input::new(&self.search).appearance(false).flex_1().px_3().cleanable(true).prefix(Icon::new(AssetIcon::Search).xsmall().text_color(muted)))
                    .child(filter_button),
            )
            .child(v_flex().id("projects-list").flex_1().min_h_0().overflow_y_scroll().children(items).children(nothing))
            .child(
                // The design system's divider, the same one the resizable panels use.
                resize_handle::<ResizePanel, ResizePanel>("projects-resize", Axis::Horizontal)
                    .inside(HandleEdge::Trailing)
                    .on_drag(ResizePanel, |_, _, _, cx| cx.new(|_| ResizePanel)),
            )
    }
}

/// The bar over the projects of `machine` (`None` for this one), the `group`th of the
/// list: the computer it is, how it is reached, and a button that shows its Lead, lit
/// when the Lead panel shows it (`lead_shown`). Following the Lead of another machine,
/// the first bar is that machine's.
fn group_header(group: usize, machine: Option<&Machine>, lead_shown: bool, shell: &WeakEntity<Shell>, cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
    let (label, state) = match machine {
        None => (this_computer(), Some("This Machine".to_string())),
        Some(machine) => {
            let state = match &machine.connection {
                Connection::Idle | Connection::Online => None,
                Connection::Connecting => Some("connecting".to_string()),
                Connection::Offline(_) => Some("offline".to_string()),
            };
            (machine.label.clone(), state)
        }
    };
    let name = machine.map(|machine| machine.name.clone());
    let shell = shell.clone();
    h_flex()
        .pl_2()
        .pr_2()
        .pt_1()
        .gap_1()
        .text_xs()
        .text_color(muted)
        .child(Icon::new(AssetIcon::Monitor).xsmall().text_color(muted))
        .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(label))
        .children(state.map(|state| div().flex_none().child(format!("· {state}"))))
        .child(div().flex_1())
        .child(
            buttons::icon_button(("show-lead", group), IconName::SquareTerminal, "Show Lead")
                .selected(lead_shown)
                .on_click(move |_, window, cx| {
                    let _ = shell.update(cx, |s, cx| s.show_lead(name.as_deref(), window, cx));
                }),
        )
}

/// The row of a project, at `position` of `list`, whose rows show the projects at `order`
/// of the engine's list: its icon as an avatar with its run state as a status dot, its name
/// and detail, and a button that closes it. Dragged, it slides up and down its list.
fn project_row(
    row: Row,
    position: usize,
    list: &ProjectList,
    order: &Rc<[usize]>,
    shell: &WeakEntity<Shell>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let (fg, muted, hover, active_bg) = (theme.foreground, theme.muted_foreground, theme.list_hover, theme.list_active);
    let ix = row.ix;
    let group: SharedString = format!("project-{ix}").into();
    let dot: Option<Hsla> = match row.run_state {
        Some(RunState::Building) => Some(rgb(theme::BUSY).into()),
        Some(RunState::Running) => Some(rgb(theme::RUNNING).into()),
        _ => None,
    };
    let (s_click, s_close, s_menu, s_move) = (shell.clone(), shell.clone(), shell.clone(), shell.clone());
    let order = order.clone();
    let move_row = move |from: usize, to: usize, _: &mut Window, cx: &mut App| {
        if let Some(shell) = s_move.upgrade() {
            shell.read(cx).ide().update(|ide| ide.move_project(order[from], order[to]));
        }
    };
    let close = div()
        .id(("close-project", ix))
        .size(px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_sm()
        .hover(|s| s.bg(hover))
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            let _ = s_close.update(cx, |s, cx| s.close_project_at(ix, window, cx));
        })
        .map(|el| {
            if row.dirty {
                el.child(div().size(px(6.)).rounded_full().bg(muted).group_hover(group.clone(), |s| s.invisible()))
            } else {
                el.child(div().invisible().group_hover(group.clone(), |s| s.visible()).child(Icon::new(IconName::Close).xsmall().text_color(muted)))
            }
        });
    let (path, remote) = (row.path.clone(), row.machine.is_some());
    let (icon, color): (Icon, Hsla) = match row.kind.as_str() {
        FOLDER_KIND => (Icon::new(IconName::Folder), rgb(theme::FOLDER).into()),
        kind => (Icon::default().path(icons::project_icon(kind)), rgb(theme::ACCENT).into()),
    };
    let row_bg = if row.active { theme.sidebar.blend(active_bg) } else { theme.sidebar };
    let avatar = div()
        .relative()
        .size(px(32.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(color.opacity(0.15))
        .child(icon.small().text_color(color))
        .when_some(dot, |el, dot| {
            // The ring takes the row's color, so the dot stands apart from the avatar.
            el.child(
                div()
                    .absolute()
                    .right(px(-1.))
                    .bottom(px(-1.))
                    .size(px(11.))
                    .rounded_full()
                    .border_2()
                    .border_color(row_bg)
                    .bg(dot)
                    .when(!row.active, |el| el.group_hover(group.clone(), |s| s.border_color(theme.sidebar.blend(hover)))),
            )
        });
    let held = sliding::is_dragged(list, position, cx);
    let row_element = h_flex()
        .id(("project", ix))
        .group(group.clone())
        .min_h(px(44.))
        .px_2()
        .py_1()
        .gap_2()
        .cursor_pointer()
        .when(row.active, |el| el.bg(active_bg))
        .when(!row.active, |el| el.hover(|s| s.bg(hover)))
        .when(held, |el| el.bg(if row.active { row_bg } else { theme.sidebar.blend(hover) }))
        .child(avatar)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    h_flex()
                        .gap_1()
                        .min_w_0()
                        .when(remote, |el| el.child(Icon::default().path(icons::REMOTE).xsmall().flex_none().text_color(rgb(theme::ACCENT))))
                        .child(div().text_sm().truncate().text_color(if row.active { fg } else { muted }).child(row.name.clone())),
                )
                .when(!row.detail.is_empty(), |el| el.child(div().text_xs().truncate().text_color(muted).child(row.detail.clone()))),
        )
        .child(close)
        .on_click(move |_, window, cx| {
            let _ = s_click.update(cx, |s, cx| s.activate(ix, window, cx));
        });
    let row_element = sliding::reorderable(row_element, list.clone(), position, Axis::Vertical, move_row, cx)
        .context_menu(move |menu, _, _| {
            let (s1, p1, p2) = (s_menu.clone(), path.clone(), path.clone());
            menu.item(PopupMenuItem::new("Close Project").on_click(move |_, window, cx| {
                let _ = s1.update(cx, |s, cx| s.close_project_at(ix, window, cx));
            }))
            .separator()
            .item(PopupMenuItem::new("Copy Full Path").on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(p1.display().to_string()));
            }))
            .when(!remote, |menu| menu.item(PopupMenuItem::new("Open Containing Folder").on_click(move |_, _, cx| cx.reveal_path(&p2))))
        });
    sliding::lifted(row_element, list, position, cx)
}

/// The line under a project's name: the plugin's detail and, for a project of
/// another machine, that machine and whether this engine reaches it.
fn detail(detail: &str, remote: Option<(String, Connection)>) -> String {
    let Some((location, connection)) = remote else {
        return detail.to_string();
    };
    let reach = match connection {
        Connection::Idle | Connection::Online => location,
        Connection::Connecting => format!("{location} (connecting)"),
        Connection::Offline(_) => format!("{location} (offline)"),
    };
    match detail.is_empty() {
        true => reach,
        false => format!("{reach} · {detail}"),
    }
}

/// Ask for a project file, or a folder when `directories`, to open; `label` is the menu entry asking.
fn prompt_open(shell: WeakEntity<Shell>, label: &str, directories: bool, window: &mut Window, cx: &mut App) {
    let prompt = label.trim_end_matches("...").to_string();
    let rx = cx.prompt_for_paths(PathPromptOptions { files: !directories, directories, multiple: false, prompt: Some(prompt.into()) });
    window
        .spawn(cx, async move |cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(path) = paths.into_iter().next() {
                    let _ = cx.update(|window, cx| shell.update(cx, |s, cx| s.open_project(path, window, cx)));
                }
            }
        })
        .detach();
}
