//! The first screen, as the desktop's Projects panel: each machine the phone
//! knows as a band (how its connection is, the buttons to its Lead and to
//! open a project there), its projects under it while expanded, each with the
//! dots of its chat's threads, then the machines that machine added, as bands
//! of their own; and in the header, at its left, the network with how many parents the machines
//! have, then the dots of the active threads of them all, which open their drawer, the bell
//! with what waits for the user, and the + to add a machine. A long press on the band
//! of a machine edits it, disconnects from it or removes it, one on a project removes it from
//! its machine's list. The same list of one machine
//! alone, under its name and a way back, is what is below its Lead.

mod load;
mod removal;

use std::collections::HashSet;

use agent_chat_ui::active::{DotState, LeadOf, dot as thread_dot, lead_mark, shown_dots};
use agent_chat_ui::chat::drawer_button;
use anyhow::Result;
use code_code_core::ide::test_machine_label;
use code_code_core::machine_name::{is_within, joined};
use code_code_core::plugin::remote::{MachineLoad, RemoteProjectInfo};
use code_code_touch_kit::{GROUP_RADIUS, TOUCH_TARGET, with_rem_size};
use code_code_view_ui::{load_bars, network};
use gpui_kit::assets::IconName;
use gpui_kit::base::Button;
use code_code_touch_kit::{BRANCH_LINE, Branch, ContextSheetExt as _, SheetHeader, open_menu, tree};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{Icon, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, ElementId, Entity, EventEmitter, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div, px, relative,
};
use gpui_kit_material::components::{MaterialButton, Ripple, TileScale};
use gpui_material_symbols::Symbol;
use loft_protocol::ThreadId;

use super::agents::AgentWatch;
use super::colors::Palette;
use super::project::CHAT_REM_SIZE;
use super::requests::Requests;
use super::{Ask, PhoneScreen, ui};
use crate::chats::ChatKey;
use crate::fleet::Fleet;
use crate::machine::{Connection, Machine};

/// The height of a machine's band: a row of Sabra2's grouped lists.
const BAND_HEIGHT: f32 = 60.;

/// The size of the Lead's mark on a machine's band: it fills more of its box than the + beside
/// it, and looks a little bigger than that one.
const LEAD_MARK_SIZE: Pixels = px(16.);

/// The space before a machine's icon on its band.
const BAND_INSET: Pixels = px(16.);

/// The room around a thread's dot, which a finger taps.
const DOT_PADDING: Pixels = px(4.);

/// The height of a project's row.
const ROW_HEIGHT: f32 = 56.;

/// The height of the line saying that a machine has no project open.
const EMPTY_HEIGHT: f32 = 40.;

/// What the buttons that add a machine say.
const ADD: &str = "Add remote code-code machine";

/// The machines and their projects.
pub(super) struct HomeScreen {
    fleet: Entity<Fleet>,
    /// The machine it lists alone; `None` for all of them.
    root: Option<Entity<Machine>>,
    /// The machines whose projects and machines are hidden, by id.
    collapsed: HashSet<String>,
    /// Why removing a machine or a project failed, to say it.
    error: Option<String>,
    /// The machine the user connects to, by id, until it is online or not reached: what
    /// is asked of them for it meanwhile shows by itself.
    connecting: Option<String>,
    /// Whether the user sees the screen.
    visible: bool,
    /// How the threads stand on the machines connected, for the projects' dots.
    agents: Entity<AgentWatch>,
    /// What waits for the user on the machines connected, for the bell to count.
    requests: Entity<Requests>,
    /// How the active threads of all the machines stand, in the drawer's order.
    dots: Vec<DotState>,
    /// Whether machines have yet to say which threads they have, besides those that stay away.
    dots_loading: bool,
    /// Where the list is scrolled to, kept while other screens are above it.
    scroll: ScrollHandle,
}

/// A machine as the list shows it.
struct Listed {
    id: String,
    name: String,
    /// Where it is reached: its host, or the machine that added it.
    address: String,
    /// How its connection is; `None` while the phone has not connected to it.
    connection: Option<Connection>,
    /// Whether it is a test machine, once it said.
    test_machine: Option<bool>,
    /// The machines it added.
    added: Vec<Listed>,
}

impl Listed {
    /// The machines added on the phone, with those reached through them.
    fn all(fleet: &Fleet, cx: &App) -> Vec<Self> {
        fleet.profiles().machines().iter().map(|profile| Self::new(fleet, profile.id.clone(), profile.name.clone(), profile.address(), cx)).collect()
    }

    /// `machine`, with those reached through it.
    fn of(machine: &Machine, fleet: &Fleet, cx: &App) -> Self {
        Self::new(fleet, machine.id().to_owned(), machine.name().to_owned(), machine.address(cx), cx)
    }

    fn is_online(&self) -> bool {
        self.connection.as_ref().is_some_and(Connection::is_online)
    }

    /// Machine `id`, named `name`, reached at `address`, with those reached through it.
    fn new(fleet: &Fleet, id: String, name: String, address: String, cx: &App) -> Self {
        let machine = fleet.connected(&id).map(|machine| machine.read(cx));
        let (connection, test_machine) = (machine.map(|machine| machine.connection().clone()), machine.and_then(Machine::is_test_machine));
        let added = connection.iter().flat_map(Connection::machines).map(|added| Self::new(fleet, joined(&id, added), added.clone(), format!("via {name}"), cx)).collect();
        Self { id, name, address, connection, test_machine, added }
    }
}

impl EventEmitter<Ask> for HomeScreen {}

impl PhoneScreen for HomeScreen {
    fn set_visible(&mut self, visible: bool, _: &mut Context<Self>) {
        self.visible = visible;
    }
}

impl HomeScreen {
    /// The list of the machine `root` alone, or of all the machines of `fleet`.
    pub(super) fn new(fleet: Entity<Fleet>, agents: Entity<AgentWatch>, requests: Entity<Requests>, root: Option<Entity<Machine>>, cx: &mut Context<Self>) -> Self {
        cx.observe(&fleet, |home, _, cx| {
            home.show_question(cx);
            cx.notify();
        })
        .detach();
        cx.observe(&agents, |_, _, cx| cx.notify()).detach();
        cx.observe(&requests, |_, _, cx| cx.notify()).detach();
        Self { fleet, root, collapsed: HashSet::new(), error: None, connecting: None, visible: false, agents, requests, dots: Vec::new(), dots_loading: false, scroll: ScrollHandle::new() }
    }

    /// Whether it lists `machine` alone.
    pub(super) fn is_of(&self, machine: &Entity<Machine>) -> bool {
        self.root.as_ref() == Some(machine)
    }

    /// Show `dots`, those of the active threads of all the machines, in the header, more of
    /// them `loading`.
    pub(super) fn set_thread_dots(&mut self, dots: Vec<DotState>, loading: bool, cx: &mut Context<Self>) {
        if self.dots != dots || self.dots_loading != loading {
            self.dots = dots;
            self.dots_loading = loading;
            cx.notify();
        }
    }

    /// Open `thread` in the chat of `project` of machine `id`.
    fn open_thread(&mut self, id: &str, project: RemoteProjectInfo, thread: ThreadId, cx: &mut Context<Self>) {
        self.start_on(&ChatKey::project(id, &project), Some(thread), cx);
        cx.emit(Ask::Project { machine: id.to_owned(), project });
    }

    /// Open the Lead of machine `id`, in its home folder `home`, on its active thread used
    /// last, or on its list of threads when none is active.
    fn open_lead(&mut self, id: &str, home: String, cx: &mut Context<Self>) {
        let chat = ChatKey::lead(id, home.clone());
        let thread = self.agents.read(cx).last_used(&chat, cx);
        self.start_on(&chat, thread, cx);
        cx.emit(Ask::Lead { machine: id.to_owned(), home });
    }

    /// Have `chat` open on `thread`, or on its list of threads for `None`.
    fn start_on(&self, chat: &ChatKey, thread: Option<ThreadId>, cx: &App) {
        if let Err(err) = self.fleet.read(cx).chats().borrow_mut().set_shown(chat, thread) {
            tracing::warn!("couldn't keep the thread to show in the chat of {}: {err:#}", chat.dir);
        }
    }

    /// Show or hide the projects of machine `id` and the machines it added.
    fn toggle(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.collapsed.remove(id) {
            self.collapsed.insert(id.to_owned());
        }
        cx.notify();
    }

    /// Remove machine `id` from the phone, or from the machine that added it: nothing
    /// changes there. The list of one machine has nothing to show once that one is gone.
    fn remove(&mut self, id: &str, cx: &mut Context<Self>) {
        let removing = self.fleet.update(cx, |fleet, cx| fleet.remove(id, cx));
        let id = id.to_owned();
        cx.spawn(async move |home, cx| {
            let removed = removing.await;
            let _ = home.update(cx, |home, cx| home.removed(&id, removed, cx));
        })
        .detach();
    }

    /// Make machine `id` a test machine, or no longer one.
    fn set_test_machine(&mut self, id: &str, on: bool, cx: &mut Context<Self>) {
        let changing = self.fleet.read(cx).set_test_machine(id, on, cx);
        cx.spawn(async move |home, cx| {
            let changed = changing.await;
            let _ = home.update(cx, |home, cx| {
                home.error = changed.err().map(|err| format!("{err:#}"));
                cx.notify();
            });
        })
        .detach();
    }

    /// Machine `id` was `removed`, or why it wasn't.
    fn removed(&mut self, id: &str, removed: Result<()>, cx: &mut Context<Self>) {
        self.error = removed.err().map(|err| format!("{err:#}"));
        if self.error.is_none() {
            self.collapsed.retain(|collapsed| !is_within(collapsed, id));
            if self.root.as_ref().is_some_and(|root| is_within(root.read(cx).id(), id)) {
                cx.emit(Ask::Forgotten);
            }
        }
        cx.notify();
    }

    /// Connect to machine `id`, which the phone has not yet, or the user disconnected from:
    /// its band then shows its projects.
    fn connect(&mut self, id: &str, cx: &mut Context<Self>) {
        self.connecting = Some(id.to_owned());
        self.fleet.update(cx, |fleet, cx| fleet.connect(id, cx));
    }

    /// Show the screen of the machine the user connects to once something is asked of
    /// them for it, unless they left meanwhile: its band then says so.
    fn show_question(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.connecting.take() else {
            return;
        };
        match self.fleet.read(cx).connected(&id).map(|machine| machine.read(cx).connection()) {
            Some(Connection::Connecting { .. }) => self.connecting = Some(id),
            Some(Connection::Asking { .. }) if self.visible => cx.emit(Ask::Machine(id)),
            _ => {}
        }
    }

    /// `machine`'s band and, while it is online and expanded, its projects and
    /// the machines it added, under it.
    fn machine(&self, machine: Listed, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let expanded = !self.collapsed.contains(&machine.id);
        let band = self.band(&machine, expanded, p, cx);
        let inside = (expanded && machine.is_online()).then(|| machine_tree(self.inside(machine, p, cx), p));
        v_flex().child(band).children(inside).into_any_element()
    }

    /// The list of `machine` alone: what it has or, while it isn't online, its band, which
    /// says what keeps it from being.
    fn alone(&self, machine: Listed, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if machine.is_online() {
            return self.inside(machine, p, cx).into_iter().map(|branch| branch.content).collect();
        }
        vec![self.band(&machine, true, p, cx)]
    }

    /// What `machine` has while it is online: its projects, or a line saying that none is
    /// open, then the machines it added.
    fn inside(&self, machine: Listed, p: &Palette, cx: &mut Context<Self>) -> Vec<Branch> {
        let Some(Connection::Connected { projects, .. }) = machine.connection else {
            return Vec::new();
        };
        let mut branches = Vec::new();
        if projects.is_empty() {
            let empty = h_flex().h(px(EMPTY_HEIGHT)).pl_1().text_sm().text_color(p.muted_foreground).child("No projects open");
            branches.push(Branch { content: empty.into_any_element(), row_height: px(EMPTY_HEIGHT) });
        }
        for (ix, project) in projects.into_iter().enumerate() {
            branches.push(Branch { content: self.project_row(&machine.id, ix, project, p, cx), row_height: px(ROW_HEIGHT) });
        }
        for added in machine.added {
            branches.push(Branch { content: self.machine(added, p, cx), row_height: px(BAND_HEIGHT) });
        }
        branches
    }

    /// The button to the Lead `of` such a machine, `id`, in its home folder `home`: a golden
    /// crown, or a green flask on a test machine, filled as the dot of the Lead's thread that
    /// tells the most.
    fn lead_button(&self, id: &str, home: String, of: LeadOf, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let threads = self.agents.read(cx).active(&ChatKey::lead(id, home.clone()), cx);
        let state = DotState::most_telling(threads.iter().map(|thread| thread.state));
        let label = match state.and_then(DotState::word) {
            Some(word) => format!("Lead, {word}"),
            None => "Lead".to_owned(),
        };
        let mark = lead_mark(of, state, LEAD_MARK_SIZE, &agent_chat_ui::theme::Palette::of(cx));
        let machine = id.to_owned();
        let button = ui::drawn_action(SharedString::from(format!("lead-of-{id}")), mark, label, p, cx.listener(move |screen, _, _, cx| {
            cx.stop_propagation();
            screen.open_lead(&machine, home.clone(), cx);
        }));
        button.into_any_element()
    }

    /// The bars of `load`, how busy machine `id` is: tapped, they open that in full, where it
    /// is measured again, which they show while `refreshing`. The button takes the room of the band's icon, its touch target reaching
    /// past it.
    fn load_button(&self, id: &str, load: MachineLoad, refreshing: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let machine = id.to_owned();
        let bars = load_bars(&load, refreshing, p.foreground, cx).into_any_element();
        let button = ui::drawn_action(SharedString::from(format!("load-of-{id}")), bars, load.describe(), p, cx.listener(move |home, _, window, cx| {
            cx.stop_propagation();
            if let Some(machine) = home.fleet.read(cx).connected(&machine).cloned() {
                load::open(&machine, window, cx);
            }
        }));
        div().flex_none().mx((ui::ICON_SIZE - TOUCH_TARGET) / 2.).child(button).into_any_element()
    }

    /// The button that opens a project on machine `id`.
    fn open_button(&self, id: &str, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let machine = id.to_owned();
        let open = ui::icon_action(SharedString::from(format!("open-on-{id}")), Symbol::ADD, "Open a project", p, cx.listener(move |_, _, _, cx| {
            cx.stop_propagation();
            cx.emit(Ask::Browse(machine.clone()));
        }));
        open.into_any_element()
    }

    /// The bell that opens the list of what waits for the user, with how much that is.
    fn inbox_button(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let count = self.requests.read(cx).open().count();
        let bell = Icon::new(IconName::Bell).with_size(ui::ICON_SIZE);
        let (bell, label) = match ui::count_badge("inbox-badge", count) {
            Some(badge) => (badge.anchor(bell.text_color(p.foreground)).into_any_element(), format!("{count} waiting for you")),
            None => (bell.text_color(p.muted_foreground).into_any_element(), "Nothing waits for you".to_owned()),
        };
        ui::drawn_action("inbox-button", bell, label, p, cx.listener(|_, _, _, cx| cx.emit(Ask::Inbox))).into_any_element()
    }

    /// The button that opens the network's graph, with how many parents the machines have: round
    /// without any, and longer by their number, with the same space at the sides.
    fn network_button(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let parents = network::parents(self.fleet.read(cx).network(cx));
        let icon = Icon::new(IconName::Network).with_size(ui::ICON_SIZE).text_color(p.foreground);
        let count = (parents > 0).then(|| div().text_sm().text_color(p.foreground).child(parents.to_string()));
        let drawn = h_flex().px((TOUCH_TARGET - ui::ICON_SIZE) / 2.).gap_1().child(icon).children(count).into_any_element();
        ui::drawn_action("network-button", drawn, network::described(parents), p, cx.listener(|_, _, _, cx| cx.emit(Ask::Network))).into_any_element()
    }

    /// The dots of the active threads of all the machines, which open their drawer; `None`
    /// while there are none and none are loading.
    fn threads_button(&self, cx: &App) -> Option<AnyElement> {
        let drawn_as_in_chat = agent_chat_ui::theme::Palette::of(cx);
        (self.dots_loading || !self.dots.is_empty()).then(|| with_rem_size(CHAT_REM_SIZE, drawer_button(&self.dots, self.dots_loading, &drawn_as_in_chat)).into_any_element())
    }

    /// `machine`'s band: the computer it is, or how busy that is once it said, a green dot while online, its name
    /// and otherwise what keeps it from being, over the address it is reached
    /// at; then, online, the buttons to its Lead and to open a project there.
    /// Tapped, it shows or hides what is under it while online,
    /// connects to the machine when the phone has not yet or the user disconnected from it,
    /// and otherwise shows the machine's screen, which says what to do. Long-pressed, it
    /// offers to edit the machine, disconnect from it while it is online, make it a test
    /// machine, or remove it, as the desktop's band does when right-clicked.
    fn band(&self, machine: &Listed, expanded: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let (id, connection) = (machine.id.clone(), machine.connection.as_ref());
        let online = connection.is_some_and(Connection::is_online);
        let (state, state_color) = state(connection, p);
        let name_color = if online {
            p.foreground
        } else {
            p.muted_foreground
        };
        let lead = connection.and_then(Connection::lead_home).map(|home| self.lead_button(&id, home, LeadOf::of(machine.test_machine == Some(true)), p, cx));
        let open = online.then(|| self.open_button(&id, p, cx));
        let refreshing = connection.is_some_and(Connection::is_refreshing_load);
        let mark = match connection.and_then(Connection::load) {
            Some(load) => self.load_button(&id, load, refreshing, p, cx),
            None => Icon::new(IconName::Monitor).with_size(ui::ICON_SIZE).text_color(name_color).into_any_element(),
        };
        let tapped = id.clone();
        let unmet = matches!(connection, None | Some(Connection::Disconnected));
        let band = TileScale::Regular
            .button(SharedString::from(format!("machine-{id}")), [true; 4])
            .accessibility_label(machine.name.clone())
            .when(online, |band| band.aria_expanded(expanded))
            .when(!state.is_empty(), |band| band.aria_description(state))
            .min_h(px(BAND_HEIGHT))
            .h(px(BAND_HEIGHT))
            .py_0()
            .flex_none()
            .pl(BAND_INSET)
            .pr_2()
            .gap_2()
            .rounded(GROUP_RADIUS)
            .bg(p.elevated)
            .child(mark)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .line_height(relative(1.3))
                    .child(
                        h_flex()
                            .gap_2()
                            .children(online.then(|| div().size(px(7.)).flex_none().rounded_full().bg(p.success)))
                            .child(div().min_w_0().truncate().font_semibold().text_color(name_color).child(machine.name.clone()))
                            .child(div().flex_none().text_sm().text_color(state_color).child(state)),
                    )
                    .child(ui::detail(machine.address.clone(), p.muted_foreground).truncate()),
            )
            .children(lead)
            .children(open)
            .on_click(cx.listener(move |home, _, _, cx| {
                if online {
                    home.toggle(&tapped, cx);
                } else if unmet {
                    home.connect(&tapped, cx);
                } else {
                    cx.emit(Ask::Machine(tapped.clone()));
                }
            }));
        let test_machine = machine.test_machine.filter(|_| online);
        let header = SheetHeader::new("Machine", IconName::Monitor).subtitle(None, machine.name.clone());
        let (home, chosen, name) = (cx.entity().downgrade(), id, machine.name.clone());
        band.context_sheet(move |window, cx| {
            let (editor, edited) = (home.clone(), chosen.clone());
            let edit = PopupMenuItem::new(format!("Edit {name}")).icon(IconName::SquarePen).on_click(move |_, _, cx| {
                let _ = editor.update(cx, |_, cx| cx.emit(Ask::EditMachine(edited.clone())));
            });
            let (leaver, left) = (home.clone(), chosen.clone());
            let disconnect = online.then(|| {
                PopupMenuItem::new(format!("Disconnect {name}")).icon(IconName::Unplug).on_click(move |_, _, cx| {
                    let _ = leaver.update(cx, |home, cx| home.fleet.update(cx, |fleet, cx| fleet.disconnect(&left, cx)));
                })
            });
            let (switcher, switched) = (home.clone(), chosen.clone());
            let switch = test_machine.map(|is_one| {
                PopupMenuItem::new(test_machine_label(is_one)).icon(IconName::FlaskConical).on_click(move |_, _, cx| {
                    let _ = switcher.update(cx, |home, cx| home.set_test_machine(&switched, !is_one, cx));
                })
            });
            let (remover, removed) = (home.clone(), chosen.clone());
            let remove = PopupMenuItem::new(format!("Remove {name}")).icon(IconName::Trash).danger().on_click(move |_, _, cx| {
                let _ = remover.update(cx, |home, cx| home.remove(&removed, cx));
            });
            open_menu(header.clone(), [edit].into_iter().chain(disconnect).chain(switch).chain([remove]).collect(), |_| {}, window, cx);
        })
        .into_any_element()
    }

    /// The row of `project`, the `ix`th of machine `id`: its tile, its name
    /// over the dots of its chat's threads. Tapped, its chat. Long-pressed, it
    /// offers to remove the project, as the desktop's row does when right-clicked.
    /// A copy tests run on has no chat: under its name is where it was sent from,
    /// and tapped it shows its files.
    fn project_row(&self, id: &str, ix: usize, project: RemoteProjectInfo, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let row_id = SharedString::from(format!("{id}-project-{ix}"));
        let name = project.name.clone();
        let (tile, under_name) = match &project.tests_of {
            Some(of) => (ui::tests_tile(), Some(ui::detail(of.origin(), p.muted_foreground).truncate().into_any_element())),
            None => (ui::tile(&project.kind), self.thread_dots(id, ix, &project, p, cx)),
        };
        let menu = self.project_menu(id, &project, cx);
        let ask = Ask::Project { machine: id.to_owned(), project };
        TileScale::Compact
            .button(row_id, [true; 4])
            .accessibility_label(name.clone())
            .min_h(px(ROW_HEIGHT))
            .h(px(ROW_HEIGHT))
            .flex_none()
            .py_0()
            .pl_1()
            .pr_3()
            .line_height(relative(1.3))
            .gap_3()
            .rounded(px(10.))
            .child(tile)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().font_weight(FontWeight::MEDIUM).child(name))
                    .children(under_name),
            )
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(ask.clone())))
            .context_sheet(menu)
            .into_any_element()
    }

    /// The dots of the threads of the chat of `project`, the `ix`th of machine
    /// `id`, as many as the chat's header shows, the idle ones left out first
    /// and the others counted after them; `None` without threads. Tapped, a dot
    /// opens its thread in the project's chat.
    fn thread_dots(&self, id: &str, ix: usize, project: &RemoteProjectInfo, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let threads = self.agents.read(cx).active_and_shown(&ChatKey::project(id, project), cx);
        if threads.is_empty() {
            return None;
        }
        let states: Vec<_> = threads.iter().map(|thread| thread.state).collect();
        let shown = shown_dots(&states);
        let hidden = threads.len() - shown.len();
        let drawn_as_in_chat = agent_chat_ui::theme::Palette::of(cx);
        let dots = threads.into_iter().enumerate().filter(|(at, _)| shown.contains(at)).map(|(_, thread)| {
            let (machine, project) = (id.to_owned(), project.clone());
            let dot_id = SharedString::from(format!("{id}-project-{ix}-thread-{}", thread.id.0));
            let dot = Button::new(dot_id.clone())
                .accessibility_label(thread.title)
                .p(DOT_PADDING)
                .cursor_pointer()
                .child(thread_dot(thread.state, &drawn_as_in_chat))
                .on_click(cx.listener(move |home, _, _, cx| {
                    cx.stop_propagation();
                    home.open_thread(&machine, project.clone(), thread.id.clone(), cx);
                }));
            Ripple::new((ElementId::from(dot_id), "ripple"), dot).round().centered()
        });
        let row = h_flex()
            .ml(-DOT_PADDING)
            .children(dots)
            .when(hidden > 0, |row| row.child(div().pl_1().text_xs().text_color(p.muted_foreground).child(format!("+{hidden}"))));
        Some(row.into_any_element())
    }
}

/// What a machine has, under its band and further in, on the branches of a line that comes
/// down from the middle of the machine's icon.
fn machine_tree(branches: Vec<Branch>, p: &Palette) -> AnyElement {
    tree(branches, px(0.), p.background, p.muted_foreground).ml(BAND_INSET + (ui::ICON_SIZE - BRANCH_LINE) / 2.).into_any_element()
}

/// What a machine's band says of its `connection` besides its name, and in
/// which color: nothing while online, unless its code-code speaks another protocol.
fn state(connection: Option<&Connection>, p: &Palette) -> (&'static str, Hsla) {
    match connection {
        Some(Connection::Connected { session, .. }) if session.welcome().peer.mismatch().is_some() => ("Other version", p.warning),
        Some(Connection::Connected { .. }) => ("", p.muted_foreground),
        None | Some(Connection::Disconnected) => ("Not connected", p.muted_foreground),
        Some(connecting @ Connection::Connecting { .. }) if connecting.approval_link().is_some() => ("Approve sign-in", p.accent),
        Some(Connection::Connecting { .. }) => ("Connecting…", p.muted_foreground),
        Some(Connection::PasswordNeeded { .. } | Connection::Asking { .. }) => ("Sign in", p.accent),
        Some(Connection::Untrusted(_)) => ("Host key changed", p.danger),
        Some(Connection::Unreachable { .. }) => ("Offline", p.muted_foreground),
    }
}

impl Render for HomeScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let (header, items) = match &self.root {
            Some(root) => {
                let machine = Listed::of(root.read(cx), self.fleet.read(cx), cx);
                let open = machine.is_online().then(|| self.open_button(&machine.id, &p, cx));
                let header = ui::header(Some(ui::back(cx)), machine.name.clone(), self.threads_button(cx).into_iter().chain([self.inbox_button(&p, cx)]).chain(open), &p);
                (header.into_any_element(), self.alone(machine, &p, cx))
            }
            None => {
                let machines = Listed::all(self.fleet.read(cx), cx);
                let add = ui::icon_action("add-machine", Symbol::ADD, ADD, &p, cx.listener(|_, _, _, cx| cx.emit(Ask::AddMachine)));
                let start = h_flex().flex_1().child(self.network_button(&p, cx));
                let header = ui::header_row(None, start, self.threads_button(cx).into_iter().chain([self.inbox_button(&p, cx), add.into_any_element()]));
                (header.into_any_element(), machines.into_iter().map(|machine| self.machine(machine, &p, cx)).collect())
            }
        };
        let error = self.error.clone().map(|error| ui::note(error, p.danger, &p).id("home-error").test_support());
        let body = if items.is_empty() {
            let add = MaterialButton::new("add-first-machine").w_full().h(px(48.)).accessibility_label(ADD).child(ADD).on_click(cx.listener(|_, _, _, cx| cx.emit(Ask::AddMachine)));
            ui::page().child(div().text_color(p.muted_foreground).child("No machines yet. Add the computer code-code runs on, as you reach it with ssh.")).child(add)
        } else {
            v_flex().px(p.gutter).pt_2().pb_6().gap_2().children(items)
        };
        ui::list_screen("home", header, v_flex().children(error).child(body), &self.scroll)
    }
}
