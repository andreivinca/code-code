//! The Projects panel: the open projects on the left of the window, as a tree rooted at
//! the machine whose Lead the Lead panel shows. Its projects come first, under the
//! panel's header; then each machine it added, which shows its projects and the machines
//! it added once expanded, as deep as they go. The header opens a project on the Lead's
//! machine, and adds a machine while that is this one; each machine's row opens a project
//! there and shows its Lead.

mod agents;
mod switch;
mod numbers;
mod open;
mod rows;
mod tree;

use agent_chat_ui::active::ActiveThreads as _;
use code_code_core::kept_chats::ChatOwner;
use code_code_core::plugin::remote::reached_through;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, v_flex};
use gpui_kit::*;

use std::collections::HashMap;
use std::rc::Rc;

use super::Shell;
use super::chat_active::ChatActiveThreads;
use super::column::{self, ResizeDrag};
use agents::AgentWatch;
use numbers::Numbered;
use code_code_chat::link::Opener;
use code_code_core::state::{ProjectsView, SharedState};
use loft_protocol::ThreadId;

use crate::ui::{buttons, panel_header};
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
    /// The machine whose projects show their numbers, while Alt is held alone.
    numbered: Option<Numbered>,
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
        Self { shell, state, width, search, _search_changed: search_changed, agents: AgentWatch::new(opener), remote_commands, numbered: None }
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
        let engine = shell.read(cx).ide().clone();
        let ide = engine.read();
        ide.projects()
            .iter()
            .enumerate()
            .filter(|(_, p)| view.shows_project(p, root))
            .map(|(ix, p)| {
                let handle = p.handle(ide.frontend());
                let workspace = handle.as_ref().map(|w| w.read());
                let machine = p.remote().map(|remote| remote.location());
                let dir = p.dir().to_string_lossy().to_string();
                let elsewhere = ide.chat_threads_elsewhere(machine.as_deref(), &dir);
                let owner = ChatOwner::Project(p.chat_project().path);
                let active = ChatActiveThreads::new(engine.clone(), machine.clone(), dir, owner).list();
                Row {
                    ix,
                    name: p.name().to_string().into(),
                    kind: p.kind().to_string(),
                    path: p.path().to_path_buf(),
                    active: ide.active() == Some(ix),
                    run_state: workspace.as_ref().map(|w| w.run_state()),
                    dirty: workspace.is_some_and(|w| w.dirty_count() > 0),
                    threads: self.agents.dots(p, agent_chat_ui::active::ThreadSet::Active, &active, &elsewhere, cx),
                    collapsed: ide.thread_rows_collapsed(ix),
                    selected: ide.selected_thread().filter(|_| ide.active() == Some(ix)).map(|thread| ThreadId(thread.to_string())),
                    owner: p.chat_project(),
                    machine,
                    editable: ide.is_editable(ix),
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
        ide.machines().iter().map(|entry| Machine { name: entry.name(), label: entry.label(), connection: entry.machine().connection(), mismatch: entry.machine().mismatch() }).collect()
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

    /// The title bar counts agents across all watched machines, even with this panel hidden.
    pub(crate) fn working_agents(&self, cx: &App) -> usize {
        self.agents.working(cx)
    }

    /// Back goes up one machine. Add opens a project on the current machine.
    fn render_header(&self, root: Option<String>, machines: &[Machine], cx: &mut Context<Self>) -> Div {
        let title = match &root {
            Some(name) => machines.iter().find(|machine| machine.name == *name).map_or(name, |machine| &machine.label).clone(),
            None => "Projects".to_owned(),
        };
        let remotes: &[RemoteCommand] = match root {
            None => &self.remote_commands,
            Some(_) => &[],
        };
        let back = root.as_deref().map(|name| {
            let shell = self.shell.clone();
            let parent = reached_through(name).map(str::to_owned);
            buttons::icon_button("lead-back", IconName::ChevronLeft, "Back", cx).on_click(move |_, window, cx| {
                let _ = shell.update(cx, |shell, cx| {
                    if let Err(error) = shell.ide().update(|ide| ide.select_lead_machine(parent.as_deref())) {
                        shell.show_error("Could not go back to the parent machine", &format!("{error:#}"), cx);
                    }
                    shell.sync(window, cx);
                });
            })
        });
        panel_header::header(cx)
            .pl(if back.is_some() {
                px(4.)
            } else {
                px(12.)
            })
            .pr_2()
            .gap_1()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .children(back)
            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(open_button("add-project", root, remotes, &self.shell, cx))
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
        let header = self.render_header(lead.clone(), &machines, cx);
        let shown = self.rows(&view, lead.as_deref(), cx);
        let muted = cx.theme().muted_foreground;
        let tree = Tree { view: &view, machines: &machines, lead: lead.as_deref(), shell: &self.shell, panel: cx.entity().downgrade(), numbered: self.numbered.as_ref() };
        let mut items = Vec::new();
        tree.add_level(tree.level(lead.as_deref(), shown), &mut items, cx);
        let nothing = (!view.search.trim().is_empty() && items.is_empty()).then(|| div().px_3().py_2().text_sm().text_color(muted).child("No projects match"));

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
    }
}
