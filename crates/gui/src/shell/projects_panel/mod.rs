//! The Projects panel: the open projects on the left of the window, as a tree rooted at
//! the machine whose Lead the Lead panel shows. Its projects come first, under the
//! panel's header; then each machine it added, which shows its projects and the machines
//! it added once expanded, as deep as they go. The header opens a project on the Lead's
//! machine, and adds a machine while that is this one; each machine's row opens a project
//! there and shows its Lead.

mod agents;
mod open;
mod rows;
mod tree;

use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use std::collections::HashMap;
use std::rc::Rc;

use super::Shell;
use super::column::{self, ResizeDrag};
use agents::AgentWatch;
use code_code_chat::link::Opener;
use code_code_core::state::{ProjectsView, SharedState};

use crate::theme;
use crate::ui::panel_header;
use crate::workspace::RemoteCommand;
use open::open_button;
use rows::Row;
use tree::{Machine, Tree};

/// The list of projects on the left. Shared by every workspace, which places it in its layout.
pub struct ProjectsPanel {
    shell: WeakEntity<Shell>,
    state: SharedState,
    width: Pixels,
    /// What the list is narrowed to: text in a project's name, path, branch or machine.
    search: Entity<InputState>,
    _search_changed: Subscription,
    /// Which projects have coding agents at work, for their rows' dots.
    agents: AgentWatch,
    /// The remote plugins' entries that add a machine, in the header's menu.
    remote_commands: Rc<[RemoteCommand]>,
}

const MIN_PANEL_WIDTH: Pixels = px(140.);
const MAX_PANEL_WIDTH: Pixels = px(600.);

impl ProjectsPanel {
    /// The panel at the width it had last time, whose header adds machines with
    /// `remote_commands`.
    pub(super) fn new(shell: WeakEntity<Shell>, state: SharedState, opener: Opener, remote_commands: Rc<[RemoteCommand]>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let width = state.borrow().projects_width.map(px).unwrap_or(px(220.)).clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search projects"));
        let search_changed = cx.subscribe(&search, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let text = input.read(cx).value().to_string();
                this.change_view(|view| view.search = text, cx);
            }
        });
        Self { shell, state, width, search, _search_changed: search_changed, agents: AgentWatch::new(opener), remote_commands }
    }

    /// Watch for agents at work on the machines of `folders`, a folder of a project
    /// listed on each, and on no others.
    pub(super) fn watch_agents(&mut self, folders: HashMap<Option<String>, String>, cx: &mut Context<Self>) {
        self.agents.watch(folders, cx);
        cx.notify();
    }

    pub fn width(&self) -> Pixels {
        self.width
    }

    /// Whether the panel is shown.
    pub fn is_visible(&self) -> bool {
        self.state.borrow().projects_panel_visible()
    }

    /// Show the panel, or hide it; saved with the next state write.
    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        self.state.borrow_mut().toggle_projects_panel();
        cx.notify();
    }

    /// How the list is shown now.
    fn view(&self) -> ProjectsView {
        self.state.borrow().projects_view.clone()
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

    /// The projects of the list that `view` shows in the tree rooted at `root`, in the
    /// list's order.
    fn rows(&self, view: &ProjectsView, root: Option<&str>, cx: &App) -> Vec<Row> {
        let Some(shell) = self.shell.upgrade() else {
            return Vec::new();
        };
        let ide = shell.read(cx).ide().read();
        ide.projects()
            .iter()
            .enumerate()
            .filter(|(_, p)| view.shows_project(p, root))
            .map(|(ix, p)| {
                let handle = p.handle(ide.frontend());
                let workspace = handle.as_ref().map(|w| w.read());
                Row {
                    ix,
                    name: p.name().to_string().into(),
                    kind: p.kind().to_string(),
                    branch: p.detail().to_string().into(),
                    path: p.path().to_path_buf(),
                    active: ide.active() == Some(ix),
                    run_state: workspace.as_ref().map(|w| w.run_state()),
                    dirty: workspace.is_some_and(|w| w.dirty_count() > 0),
                    machine: p.remote().map(|remote| remote.location()),
                    agents_working: self.agents.is_working(p.remote().map(|remote| remote.location()).as_deref(), p.dir(), cx),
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
        self.change_view(|view| view.toggle(name), cx);
    }

    /// The panel's header, above the search: the heading of the tree's root, with the
    /// button that opens a project on `root`, the machine whose Lead shows (`None` for
    /// this one), and adds a machine while that is this one: machines are added from
    /// here only.
    fn render_header(&self, root: Option<String>, cx: &mut Context<Self>) -> Div {
        let remotes: &[RemoteCommand] = match root {
            None => &self.remote_commands,
            Some(_) => &[],
        };
        panel_header::header(cx)
            .pl_3()
            .pr_2()
            .gap_1()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(div().flex_1().min_w_0().font_weight(FontWeight::SEMIBOLD).child("Projects"))
            .child(open_button("add-project", root, remotes, &self.shell, cx))
    }
}

impl ProjectsPanel {
    /// The line at the panel's foot: how many agents are at work, how many projects are
    /// open and how many of the `machines` added there are.
    fn render_footer(&self, machines: usize, cx: &App) -> Div {
        let theme = cx.theme();
        let agents = self.agents.working(cx);
        let projects = self.shell.upgrade().map_or(0, |shell| shell.read(cx).ide().read().projects().len());
        let working = (agents > 0).then(|| {
            h_flex()
                .gap_1p5()
                .child(div().size(px(6.)).rounded_full().bg(rgb(theme::BADGE_TEXT)))
                .child(format!("{} working", counted(agents, "agent", "agents")))
        });
        let open = match machines {
            0 => counted(projects, "project", "projects"),
            machines => format!("{} · {}", counted(projects, "project", "projects"), counted(machines, "machine", "machines")),
        };
        h_flex()
            .flex_none()
            .gap_2()
            .px_3()
            .py_2()
            .border_t_1()
            .border_color(theme.border)
            .text_xs()
            .text_color(theme.muted_foreground)
            .children(working)
            .child(div().flex_1())
            .child(open)
    }
}

/// `count` followed by the noun that goes with it: `one` for 1, `many` otherwise.
fn counted(count: usize, one: &str, many: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        count => format!("{count} {many}"),
    }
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
        let shown = self.rows(&view, lead.as_deref(), cx);
        let muted = cx.theme().muted_foreground;
        let tree = Tree { view: &view, machines: &machines, lead: lead.as_deref(), shell: &self.shell, panel: cx.entity().downgrade() };
        let mut items = Vec::new();
        tree.add_level(lead.as_deref(), shown, &mut items, cx);
        let nothing = (!view.search.trim().is_empty() && items.is_empty()).then(|| div().px_3().py_2().text_xs().text_color(muted).child("No projects match"));

        v_flex()
            .id("projects-panel")
            .relative()
            .size_full()
            .bg(background)
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<ResizeDrag<Self>>, _, cx| {
                this.width = column::dragged_width(e, MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
                // Saved with the next state write (switching projects, opening files, closing).
                this.state.borrow_mut().projects_width = Some(f32::from(this.width));
                cx.notify();
            }))
            .child(header)
            .child(
                panel_header::header(cx)
                    .child(Input::new(&self.search).appearance(false).flex_1().px_3().cleanable(true).prefix(Icon::new(AssetIcon::Search).xsmall().text_color(muted))),
            )
            .child(v_flex().id("projects-list").flex_1().min_h_0().overflow_y_scroll().px_2().py_1p5().children(items).children(nothing))
            .child(self.render_footer(machines.len(), cx))
            .child(column::divider::<Self>("projects-resize"))
    }
}
