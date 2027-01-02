//! The Projects panel: the open projects on the left of the window, as a tree rooted at
//! the machine whose Lead the Lead panel shows. Its projects come first, under the
//! panel's header; then each machine it added, which shows its projects and the machines
//! it added once expanded, as deep as they go. The header opens a project on the Lead's
//! machine, and adds a machine while that is this one; each machine's row opens a project
//! there and shows its Lead.

mod keys;
mod load;
mod numbers;
mod open;
mod rows;
mod tree;

use agent_chat_ui::active::{LeadOf, ThreadSet};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, v_flex};
use gpui_kit::*;

use std::rc::Rc;

use super::column::{self, ResizeDrag};
use super::{ProjectThreads, RemoteCommand, Shell};
use keys::Choice;
use numbers::Numbered;
use code_code_core::Ide;
use code_code_core::ide::ProjectsView;
use code_code_core::machine_name::{HERE, reached_through};
use code_code_core::runtime::Model;
use code_code_core::state::SharedState;
use loft_protocol::ThreadId;

use crate::theme;
use crate::ui::{buttons, panel_header};
use load::load_button;
use open::open_button;
use rows::Row;
use tree::{Machine, Tree};

/// The list of projects on the left. Shared by every workspace, which places it in its layout.
pub struct ProjectsPanel {
    shell: WeakEntity<Shell>,
    /// The engine, whose projects and machines it lists.
    ide: Model<Ide>,
    state: SharedState,
    width: Pixels,
    /// What the list is narrowed to: text in a project's name, path, branch or machine.
    search: Entity<InputState>,
    _search_changed: Subscription,
    /// The threads of the projects' chats, for their rows.
    threads: Entity<ProjectThreads>,
    _threads_changed: Subscription,
    /// The remote plugins' entries that add a machine, in the header's menu.
    remote_commands: Rc<[RemoteCommand]>,
    /// The machine whose projects show their numbers, while Alt is held alone.
    numbered: Option<Numbered>,
    /// The row chosen with the keyboard.
    chosen: Option<Choice>,
    focus: FocusHandle,
}

const MIN_PANEL_WIDTH: Pixels = px(140.);
const MAX_PANEL_WIDTH: Pixels = px(600.);

impl ProjectsPanel {
    /// The panel at the width it had last time, whose header adds machines with
    /// `remote_commands`.
    pub(super) fn new(shell: WeakEntity<Shell>, ide: Model<Ide>, threads: Entity<ProjectThreads>, state: SharedState, remote_commands: Rc<[RemoteCommand]>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let width = state.borrow().window.projects_width.map(px).unwrap_or(px(220.)).clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search projects"));
        let search_changed = cx.subscribe(&search, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let text = input.read(cx).value().to_string();
                this.change_view(|view| view.search = text);
            }
        });
        let threads_changed = cx.observe(&threads, |_, _, cx| cx.notify());
        Self { shell, ide, state, width, search, _search_changed: search_changed, threads, _threads_changed: threads_changed, remote_commands, numbered: None, chosen: None, focus: cx.focus_handle() }
    }

    pub fn width(&self) -> Pixels {
        self.width
    }

    /// Make it as wide as `width`, within its limits; saved with the next state write
    /// (switching projects, opening files, closing).
    pub fn set_width(&mut self, width: Pixels, cx: &mut Context<Self>) {
        self.width = width.clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
        self.state.borrow_mut().window.projects_width = Some(f32::from(self.width));
        cx.notify();
    }

    /// Whether the panel is shown.
    pub fn is_visible(&self) -> bool {
        self.state.borrow().window.projects_panel_visible()
    }

    /// Show the panel, or hide it; saved with the next state write.
    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        self.state.borrow_mut().window.toggle_projects_panel();
        cx.notify();
    }

    /// How the list is shown now.
    fn view(&self) -> ProjectsView {
        self.ide.read().projects_view().clone()
    }

    /// Show the list as `change` makes of how it is shown now; the engine says when it changed.
    fn change_view(&self, change: impl FnOnce(&mut ProjectsView)) {
        let mut view = self.view();
        change(&mut view);
        self.ide.update(|ide| ide.set_projects_view(view));
    }

    /// The projects of the list that `view` shows in the tree rooted at `root`, in the
    /// list's order.
    fn rows(&self, view: &ProjectsView, root: Option<&str>, cx: &App) -> Vec<Row> {
        let ide = self.ide.read();
        let threads = self.threads.read(cx);
        ide.projects()
            .iter()
            .enumerate()
            .filter(|(_, p)| view.shows_project(p, root))
            .map(|(ix, p)| {
                let handle = p.handle(ide.frontend());
                let workspace = handle.as_ref().map(|w| w.read());
                // A loaded workspace follows its branch; the list has the one found when it was last opened.
                let branch = workspace.as_ref().and_then(|w| w.branch()).unwrap_or(p.detail()).to_string();
                Row {
                    ix,
                    name: p.name().to_string().into(),
                    branch: branch.into(),
                    kind: p.kind().to_string(),
                    path: p.path().to_path_buf(),
                    active: ide.active() == Some(ix),
                    run_state: workspace.as_ref().map(|w| w.run_state()),
                    dirty: workspace.is_some_and(|w| w.dirty_count() > 0),
                    threads: threads.of_project(p, ThreadSet::Active, cx),
                    selected: ide.selected_thread().filter(|_| ide.active() == Some(ix)).map(|thread| ThreadId(thread.to_string())),
                    owner: p.reference(),
                    machine: p.machine(),
                    editable: ide.is_editable(ix),
                    tests_of: p.tests_of().cloned(),
                }
            })
            .collect()
    }

    /// The machines added here, in the order they were added, then those they added.
    fn machines(&self) -> Vec<Machine> {
        let ide = self.ide.read();
        ide.machines().iter().map(|entry| Machine { name: entry.name(), label: entry.label(), connection: entry.machine().connection(), mismatch: entry.machine().mismatch(), load: entry.machine().load(), refreshing_load: entry.machine().is_refreshing_load(), test_machine: entry.machine().is_test_machine(), lead: LeadOf::of(ide.is_known_test_machine(Some(&entry.name()))) }).collect()
    }

    /// The machine whose Lead the Lead panel shows; `None` for this one.
    fn lead_machine(&self) -> Option<String> {
        self.ide.read().lead_machine().map(|machine| machine.name())
    }

    /// Expand the machine `name`, connecting to it, or collapse it.
    fn toggle_machine(&self, name: &str) {
        self.change_view(|view| view.toggle(name));
    }

    /// The bars of how busy the machine whose projects show first is, the one `root` (this
    /// one for `None`), once it said.
    fn root_load(&self, root: Option<&str>, cx: &App) -> Option<AnyElement> {
        let name = root.unwrap_or(HERE);
        let ide = self.ide.read();
        let machine = ide.machine(name)?;
        Some(load_button(name, &machine.load()?, machine.is_refreshing_load(), &self.shell, cx))
    }

    /// Back goes up one machine. Add opens a project on the current machine, which a flask
    /// marks as a test machine.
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
        let load = self.root_load(root.as_deref(), cx);
        let flask = self.ide.read().is_known_test_machine(root.as_deref()).then(|| Icon::new(AssetIcon::FlaskConical).small().flex_none().text_color(rgb(theme::TEST_MACHINE)));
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
            .children(load)
            .children(flask)
            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(open_button("add-project", root, remotes, &self.shell, cx))
    }
}

impl Focusable for ProjectsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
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
        let machines = self.machines();
        let lead = self.lead_machine();
        let header = self.render_header(lead.clone(), &machines, cx);
        let shown = self.rows(&view, lead.as_deref(), cx);
        let muted = cx.theme().muted_foreground;
        let tree = Tree { view: &view, machines: &machines, lead: lead.as_deref(), shell: &self.shell, panel: cx.entity().downgrade(), threads: &self.threads, numbered: self.numbered.as_ref(), chosen: self.choice_shown(window, cx) };
        let items = tree.root(tree.level(lead.as_deref(), shown), cx);
        let nothing = (!view.search.trim().is_empty() && items.is_empty()).then(|| div().px_3().py_2().text_sm().text_color(muted).child("No projects match"));

        v_flex()
            .id("projects-panel")
            .test_support()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::on_key))
            .relative()
            .size_full()
            .bg(background)
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<ResizeDrag<Self>>, _, cx| this.set_width(column::dragged_width(e), cx)))
            .child(header)
            .child(
                panel_header::header(cx)
                    .child(Input::new(&self.search).appearance(false).flex_1().px_3().cleanable(true).prefix(Icon::new(AssetIcon::Search).xsmall().text_color(muted))),
            )
            .child(v_flex().id("projects-list").flex_1().min_h_0().overflow_y_scroll().px_2().py_1p5().children(items).children(nothing))
    }
}
