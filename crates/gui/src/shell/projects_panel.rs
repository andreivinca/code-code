//! The Projects panel: the open projects on the left of the window, as a tree rooted at
//! the machine whose Lead the Lead panel shows. Its projects come first, under the
//! panel's header; then each machine it added, which shows its projects and the machines
//! it added once expanded, as deep as they go. The header opens a project on the Lead's
//! machine; each machine's row opens one there and shows its Lead.

use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::resizable::{HandleEdge, resize_handle};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::Shell;
use code_code_core::plugin::FOLDER_KIND;
use code_code_core::plugin::remote::{Connection, Opening, reached_through};
use code_code_core::state::{ProjectsView, SharedState, is_under};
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
        ProjectsView { search: state.projects_search.clone(), expanded: state.projects_expanded.clone() }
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

    /// Expand the machine `name`, connecting to it, or collapse it.
    fn toggle_machine(&self, name: &str, cx: &App) {
        self.change_view(
            |view| {
                if view.expanded.iter().any(|expanded| expanded == name) {
                    view.expanded.retain(|expanded| expanded != name);
                } else {
                    view.expanded.push(name.to_string());
                }
            },
            cx,
        );
    }

    /// The heading of the tree's root, under the search, with the button that opens a
    /// project on `root`, the machine whose Lead shows (`None` for this one).
    fn render_header(&self, root: Option<String>, cx: &mut Context<Self>) -> Div {
        h_flex()
            .pl_2()
            .pr_2()
            .pt_1()
            .gap_1()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(div().flex_1().min_w_0().font_weight(FontWeight::SEMIBOLD).child("Projects"))
            .child(open_button("add-project", root, &self.shell, cx))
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
        let machines = self.machines(cx);
        let lead = self.lead_machine(cx);
        let header = self.render_header(lead.clone(), cx);
        let shown: Vec<Row> = self.rows(cx).into_iter().filter(|row| view.shows(&row.name, &row.path, &row.branch, row.machine.as_deref(), lead.as_deref())).collect();
        let muted = cx.theme().muted_foreground;
        let tree = Tree { view: &view, machines: &machines, lead: lead.as_deref(), shell: &self.shell, panel: cx.entity().downgrade() };
        let mut items = Vec::new();
        tree.add_level(lead.as_deref(), None, shown, &mut items, cx);
        let nothing = (!view.search.trim().is_empty() && items.is_empty()).then(|| div().px_3().py_2().text_xs().text_color(muted).child("No projects match"));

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
            .child(
                h_flex()
                    .flex_none()
                    .h(tabs::STRIP_HEIGHT)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(Input::new(&self.search).appearance(false).flex_1().px_3().cleanable(true).prefix(Icon::new(AssetIcon::Search).xsmall().text_color(muted))),
            )
            .child(v_flex().id("projects-list").flex_1().min_h_0().overflow_y_scroll().child(header).children(items).children(nothing))
            .child(
                // The design system's divider, the same one the resizable panels use.
                resize_handle::<ResizePanel, ResizePanel>("projects-resize", Axis::Horizontal)
                    .inside(HandleEdge::Trailing)
                    .on_drag(ResizePanel, |_, _, _, cx| cx.new(|_| ResizePanel)),
            )
    }
}

/// What the tree of the list is drawn from.
struct Tree<'a> {
    view: &'a ProjectsView,
    machines: &'a [Machine],
    /// The machine whose Lead the Lead panel shows, the root; `None` for this one.
    lead: Option<&'a str>,
    shell: &'a WeakEntity<Shell>,
    panel: WeakEntity<ProjectsPanel>,
}

impl Tree<'_> {
    /// Add to `items` the level of `machine` (`None` for this one): its projects among
    /// `shown`, then the machines it added, each with its own level under it while
    /// expanded (or while searching finds projects in it). The rows of a machine's level
    /// carry `guides`, those of the levels around it, then their own branch; the rows of
    /// the root level (`guides` `None`) carry none.
    fn add_level(&self, machine: Option<&str>, guides: Option<&[Guide]>, shown: Vec<Row>, items: &mut Vec<AnyElement>, cx: &App) {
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
        let guides_of = |position: usize| branch(guides, position + 1 == count);
        if empty {
            let row_guides = guides_of(0);
            let muted = cx.theme().muted_foreground;
            let message = div().relative().pl(indent(row_guides.len()) + px(4.)).py_1().text_xs().text_color(muted).children(guide_lines(&row_guides, cx)).child("No projects open");
            items.push(message.into_any_element());
        } else if !own.is_empty() {
            let list = ProjectList(machine.map(str::to_string));
            let order: Rc<[usize]> = own.iter().map(|row| row.ix).collect();
            let rows: Vec<AnyElement> = own.into_iter().enumerate().map(|(position, row)| project_row(row, position, &guides_of(position), &list, &order, self.shell, cx)).collect();
            let id: SharedString = format!("project-list-{}", machine.unwrap_or_default()).into();
            items.push(sliding::confine(v_flex().id(id), list, px(0.)).children(rows).into_any_element());
        }
        let first = count - added.len();
        for (offset, (entry, inside)) in added.into_iter().enumerate() {
            let row_guides = guides_of(first + offset);
            let expanded = searching || self.view.expanded.iter().any(|expanded| *expanded == entry.name);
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
        let detail = match &machine.connection {
            Connection::Idle | Connection::Online => machine.name.clone(),
            Connection::Connecting => format!("{} · connecting", machine.name),
            Connection::Offline(_) => format!("{} · offline", machine.name),
        };
        let chevron = match expanded {
            true => IconName::ChevronDown,
            false => IconName::ChevronRight,
        };
        let accent: Hsla = rgb(theme::ACCENT).into();
        let avatar = div()
            .size(px(32.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border_1()
            .border_color(accent.opacity(0.45))
            .child(Icon::default().path(icons::REMOTE).small().text_color(accent));
        let name = machine.name.clone();
        let (panel, toggled) = (self.panel.clone(), name.clone());
        let toggle = h_flex()
            .id(SharedString::from(format!("expand-{name}")))
            .flex_1()
            .min_w_0()
            .gap_2()
            .cursor_pointer()
            .child(avatar)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        h_flex()
                            .gap_1()
                            .min_w_0()
                            .child(div().text_sm().truncate().text_color(muted).child(machine.label.clone()))
                            .child(Icon::new(chevron).xsmall().flex_none().text_color(muted)),
                    )
                    .child(div().text_xs().truncate().text_color(muted).child(detail)),
            )
            .on_click(move |_, _, cx| {
                let _ = panel.read_with(cx, |panel, cx| panel.toggle_machine(&toggled, cx));
            });
        let removable = reached_through(&name).is_none().then(|| (name.clone(), machine.label.clone()));
        let remover = self.shell.clone();
        h_flex()
            .id(SharedString::from(format!("machine-{name}")))
            .relative()
            .min_h(px(44.))
            .pl(indent(guides.len()))
            .pr_1()
            .py_1()
            .gap_1()
            .hover(|row| row.bg(hover))
            .children(guide_lines(guides, cx))
            .child(toggle)
            .children((self.lead != Some(name.as_str())).then(|| lead_button(SharedString::from(format!("lead-of-{name}")), Some(name.clone()), self.shell)))
            .child(open_button(SharedString::from(format!("open-on-{name}")), Some(name.clone()), self.shell, cx))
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

/// What the tree draws beside a row for one level around it.
#[derive(Clone, Copy, PartialEq)]
enum Guide {
    /// The level's line passes by: its machine has rows further down.
    Pass,
    /// Nothing: its machine has no rows further down.
    Blank,
    /// The row's own branch off its machine's line, which goes on further down.
    Branch,
    /// The row's own branch, its machine's last row, where the line ends.
    LastBranch,
}

impl Guide {
    /// What the level draws beside the rows under the row it is beside.
    fn below(self) -> Guide {
        match self {
            Guide::Pass | Guide::Branch => Guide::Pass,
            Guide::Blank | Guide::LastBranch => Guide::Blank,
        }
    }
}

/// The guides of a row of a level whose rows carry `around` (`None` at the root, which has
/// no line), the `last` of its level or not.
fn branch(around: Option<&[Guide]>, last: bool) -> Vec<Guide> {
    let Some(around) = around else {
        return Vec::new();
    };
    let own = match last {
        true => Guide::LastBranch,
        false => Guide::Branch,
    };
    around.iter().copied().chain([own]).collect()
}

/// The dashed lines of `guides` beside a row: each level's line runs under the avatar of
/// the machine of that level.
fn guide_lines(guides: &[Guide], cx: &App) -> Vec<Div> {
    let color = cx.theme().muted_foreground.opacity(0.5);
    let line = |level: usize| div().absolute().left(indent(level) + px(16.)).w(px(0.)).border_l_1().border_dashed().border_color(color);
    let branch = |level: usize| div().absolute().left(indent(level) + px(16.)).top(relative(0.5)).w(px(6.)).h(px(0.)).border_t_1().border_dashed().border_color(color);
    guides
        .iter()
        .enumerate()
        .flat_map(|(level, guide)| match guide {
            Guide::Blank => Vec::new(),
            Guide::Pass => vec![line(level).top_0().bottom_0()],
            Guide::Branch => vec![line(level).top_0().bottom_0(), branch(level)],
            Guide::LastBranch => vec![line(level).top_0().h(relative(0.5)), branch(level)],
        })
        .collect()
}

/// How far in the rows `depth` levels into the tree start: past the lines of the levels
/// around them.
fn indent(depth: usize) -> Pixels {
    px(6. + 24. * depth as f32)
}

/// The button that shows the Lead of `machine` (`None` for this one).
fn lead_button(id: impl Into<ElementId>, machine: Option<String>, shell: &WeakEntity<Shell>) -> impl IntoElement {
    let shell = shell.clone();
    buttons::icon_button(id, IconName::SquareTerminal, "Show Lead").on_click(move |_, window, cx| {
        let _ = shell.update(cx, |s, cx| s.show_lead(machine.as_deref(), window, cx));
    })
}

/// The row of a project, with the tree's `guides` beside it, at `position` of `list`, whose
/// rows show the projects at `order` of the engine's list: its icon as an avatar with its run state as a status dot, its name
/// and detail, and a button that closes it. Dragged, it slides up and down its list.
fn project_row(
    row: Row,
    position: usize,
    guides: &[Guide],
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
        .relative()
        .min_h(px(44.))
        .pl(indent(guides.len()))
        .pr_2()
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
            menu.item(PopupMenuItem::new("Remove Project").on_click(move |_, window, cx| {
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

/// The button whose menu opens a project file or a folder of `machine` (`None` for this one).
fn open_button(id: impl Into<ElementId>, machine: Option<String>, shell: &WeakEntity<Shell>, cx: &App) -> AnyElement {
    let shell = shell.clone();
    let project_files = shell.upgrade().map(|s| s.read(cx).project_file_openings(machine.as_deref())).unwrap_or_default();
    buttons::icon_button(id, IconName::Plus, "Add Project").dropdown_menu(move |menu, _, _| {
        project_files.iter().cloned().chain([Opening::Folder]).fold(menu, |menu, opening| {
            let (shell, machine) = (shell.clone(), machine.clone());
            menu.item(PopupMenuItem::new(opening.label().to_string()).on_click(move |_, window, cx| match &machine {
                Some(machine) => {
                    let _ = shell.update(cx, |s, cx| s.start_open_flow(machine, opening.clone(), window, cx));
                }
                None => prompt_open(shell.clone(), &opening, window, cx),
            }))
        })
    })
    .into_any_element()
}

/// Ask for the project file or the folder of `opening` to open.
fn prompt_open(shell: WeakEntity<Shell>, opening: &Opening, window: &mut Window, cx: &mut App) {
    let prompt = opening.label().trim_end_matches("...").to_string();
    let directories = *opening == Opening::Folder;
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
