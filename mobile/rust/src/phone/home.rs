//! The first screen, as the desktop's Projects panel: each machine the phone
//! knows as a band (how its connection is, the buttons to its Lead and to
//! open a project there), its projects under it while expanded, each with the
//! dots of its chat's threads; and the header's + to add a machine. A long
//! press on a band removes the machine.

pub(super) mod agents;

use std::collections::{HashMap, HashSet};

use agent_chat_ui::active::{dot as thread_dot, shown_dots};
use code_code_core::kept_chats::ChatOwner;
use code_code_core::plugin::remote::RemoteProjectInfo;
use code_code_touch_kit::GROUP_RADIUS;
use gpui_kit::assets::IconName;
use gpui_kit::base::Button;
use code_code_touch_kit::{ContextSheetExt as _, SheetHeader, open_menu};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{Icon, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, ElementId, Entity, EventEmitter, FontWeight, Hsla, IntoElement, ParentElement as _, Pixels, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, px, relative,
};
use gpui_kit_material::components::{MaterialButton, Ripple, TileScale};
use gpui_kit_material::icons::Icon as MaterialIcon;
use gpui_material_symbols::Symbol;
use loft_protocol::ThreadId;

use self::agents::AgentWatch;
use super::{Ask, PhoneScreen, ui};
use crate::fleet::Fleet;
use crate::machine::Connection;
use crate::phone::colors::Palette;
use crate::profiles::Profile;

/// The height of a machine's band: a row of Sabra2's grouped lists.
const BAND_HEIGHT: f32 = 60.;

/// The space before a machine's icon on its band.
const BAND_INSET: Pixels = px(16.);

/// The space between the line beside a machine's projects and their rows.
const BRANCH_GAP: Pixels = px(8.);

/// The room around a thread's dot, which a finger taps.
const DOT_PADDING: Pixels = px(4.);

/// The height of a project's row.
const ROW_HEIGHT: f32 = 56.;

/// The machines and their projects.
pub(super) struct HomeScreen {
    fleet: Entity<Fleet>,
    /// The machines whose projects are hidden, by profile id.
    collapsed: HashSet<String>,
    /// Why removing a machine failed, to say it.
    error: Option<String>,
    /// How the threads stand on the machines connected, for the projects' dots.
    pub(super) agents: AgentWatch,
}

impl EventEmitter<Ask> for HomeScreen {}

impl PhoneScreen for HomeScreen {}

impl HomeScreen {
    pub(super) fn new(fleet: Entity<Fleet>, cx: &mut Context<Self>) -> Self {
        cx.observe(&fleet, |home, _, cx| {
            home.watch_agents(cx);
            cx.notify();
        })
        .detach();
        let mut home = Self { fleet, collapsed: HashSet::new(), error: None, agents: AgentWatch::new() };
        home.watch_agents(cx);
        home
    }

    /// Watch how the threads stand on each machine connected, from its home
    /// folder or else one of its projects', and on no others.
    fn watch_agents(&mut self, cx: &mut Context<Self>) {
        let fleet = self.fleet.read(cx);
        let folders: HashMap<_, _> = fleet
            .profiles()
            .machines()
            .iter()
            .filter_map(|profile| {
                let machine = fleet.connected(&profile.id)?;
                let Connection::Connected { session, projects } = machine.read(cx).connection() else {
                    return None;
                };
                let dir = super::lead_folder(session).or_else(|| Some(projects.first()?.dir.to_string_lossy().into_owned()))?;
                Some((profile.id.clone(), (machine.clone(), dir)))
            })
            .collect();
        self.agents.watch(folders, cx);
    }

    /// Open `thread` in the chat of `project` of machine `id`.
    fn open_thread(&mut self, id: &str, project: RemoteProjectInfo, thread: ThreadId, cx: &mut Context<Self>) {
        let dir = project.dir.to_string_lossy().into_owned();
        let owner = ChatOwner::Project(project.path.clone());
        if let Err(err) = self.fleet.read(cx).chats().borrow_mut().set_shown(id, &dir, &owner, Some(thread)) {
            tracing::warn!("couldn't keep the thread to show in the chat of {dir}: {err:#}");
        }
        cx.emit(Ask::Project { machine: id.to_owned(), project });
    }

    /// Show or hide the projects of machine `id`.
    fn toggle(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.collapsed.remove(id) {
            self.collapsed.insert(id.to_owned());
        }
        cx.notify();
    }

    /// Remove machine `id` from the phone: it no longer reaches it, nothing
    /// changes there.
    fn remove(&mut self, id: &str, cx: &mut Context<Self>) {
        self.collapsed.remove(id);
        self.error = self.fleet.update(cx, |fleet, cx| fleet.forget(id, cx)).err().map(|err| format!("{err:#}"));
        cx.notify();
    }

    /// The band of `profile`'s machine, connected as `connection`: the
    /// computer it is, a green dot while online, its name and otherwise what
    /// keeps it from being; then, online, the buttons to its Lead and to open a
    /// project there, and the chevron. Tapped, it shows or hides its projects
    /// while online, and otherwise the machine's screen, which says what to do.
    /// Long-pressed, it offers to remove the machine, as the desktop's band
    /// does when right-clicked.
    fn band(&self, profile: &Profile, connection: Option<&Connection>, expanded: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let id = profile.id.clone();
        let online = matches!(connection, Some(Connection::Connected { .. }));
        let (state, state_color) = state(connection, p);
        let name_color = if online {
            p.foreground
        } else {
            p.muted_foreground
        };
        let home = match connection {
            Some(Connection::Connected { session, .. }) => super::lead_folder(session),
            _ => None,
        };
        let lead = home.map(|home| {
            let ask = Ask::Lead { machine: id.clone(), home };
            ui::icon_action(SharedString::from(format!("lead-of-{id}")), MaterialIcon::new(IconName::Crown.path()), "Lead", p, cx.listener(move |_, _, _, cx| {
                cx.stop_propagation();
                cx.emit(ask.clone());
            }))
        });
        let open = online.then(|| {
            let id = id.clone();
            ui::icon_action(SharedString::from(format!("open-on-{id}")), Symbol::ADD, "Open a project", p, cx.listener(move |_, _, _, cx| {
                cx.stop_propagation();
                cx.emit(Ask::Browse(id.clone()));
            }))
        });
        let chevron = online.then(|| Icon::new(if expanded {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        }).with_size(ui::ICON_SIZE).text_color(p.muted_foreground));
        let tapped = id.clone();
        let header = SheetHeader::new("Machine", IconName::Monitor).subtitle(None, profile.name.clone());
        let (home, removed, label) = (cx.entity().downgrade(), id.clone(), format!("Remove {}", profile.name));
        TileScale::Regular
            .button(SharedString::from(format!("machine-{id}")), [true; 4])
            .accessibility_label(profile.name.clone())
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
            .child(Icon::new(IconName::Monitor).with_size(ui::ICON_SIZE).text_color(name_color))
            .children(online.then(|| div().size(px(7.)).flex_none().rounded_full().bg(p.success)))
            .child(div().flex_none().font_semibold().text_color(name_color).child(profile.name.clone()))
            .child(div().flex_1().min_w_0().truncate().text_sm().text_color(state_color).child(state))
            .children(lead)
            .children(open)
            .children(chevron.map(|chevron| div().px_2().child(chevron)))
            .on_click(cx.listener(move |home, _, _, cx| {
                if online {
                    home.toggle(&tapped, cx);
                } else {
                    cx.emit(Ask::Machine(tapped.clone()));
                }
            }))
            .context_sheet(move |window, cx| {
                let (home, removed) = (home.clone(), removed.clone());
                let action = PopupMenuItem::new(label.clone()).icon(IconName::Trash).danger().on_click(move |_, _, cx| {
                    let _ = home.update(cx, |home, cx| home.remove(&removed, cx));
                });
                open_menu(header.clone(), vec![action], |_| {}, window, cx);
            })
            .into_any_element()
    }

    /// The row of `project`, the `ix`th of machine `id`: its tile, its name
    /// over the dots of its chat's threads. Tapped, its chat.
    fn project_row(&self, id: &str, ix: usize, project: RemoteProjectInfo, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let row_id = SharedString::from(format!("{id}-project-{ix}"));
        let (name, kind) = (project.name.clone(), project.kind.clone());
        let dots = self.thread_dots(id, ix, &project, p, cx);
        let ask = Ask::Project { machine: id.to_owned(), project };
        TileScale::Compact
            .button(row_id, [true; 4])
            .accessibility_label(name.clone())
            .min_h(px(ROW_HEIGHT))
            .h(px(ROW_HEIGHT))
            .flex_none()
            .py_0()
            .px_3()
            .line_height(relative(1.3))
            .gap_3()
            .rounded(px(10.))
            .child(ui::tile(&kind))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().font_weight(FontWeight::MEDIUM).child(name))
                    .children(dots),
            )
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(ask.clone())))
            .into_any_element()
    }

    /// The dots of the threads of the chat of `project`, the `ix`th of machine
    /// `id`, as many as the chat's header shows, the idle ones left out first
    /// and the others counted after them; `None` without threads. Tapped, a dot
    /// opens its thread in the project's chat.
    fn thread_dots(&self, id: &str, ix: usize, project: &RemoteProjectInfo, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let threads = self.agents.dots(id, Some(project), &project.dir, &self.fleet.read(cx).chats().borrow(), true, cx);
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

/// The rows of a machine's projects, under its band: further in, with a line
/// beside them down from the middle of the machine's icon, as the desktop's
/// Projects panel draws them.
fn branch(rows: Vec<AnyElement>, p: &Palette) -> AnyElement {
    v_flex().ml(BAND_INSET + ui::ICON_SIZE / 2.).pl(BRANCH_GAP).gap_1().border_l_1().border_color(p.border).children(rows).into_any_element()
}

/// What a machine's band says of its `connection` besides its name, and in
/// which color: nothing while online, unless its code-code speaks another protocol.
fn state(connection: Option<&Connection>, p: &Palette) -> (&'static str, Hsla) {
    match connection {
        Some(Connection::Connected { session, .. }) if session.welcome().peer.mismatch().is_some() => ("Other version", p.warning),
        None | Some(Connection::Connected { .. }) => ("", p.muted_foreground),
        Some(Connection::Connecting) => ("Connecting…", p.muted_foreground),
        Some(Connection::PasswordNeeded { .. }) => ("Sign in", p.accent),
        Some(Connection::Untrusted(_)) => ("Host key changed", p.danger),
        Some(Connection::Unreachable { .. }) => ("Offline", p.muted_foreground),
    }
}

impl Render for HomeScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let profiles: Vec<(Profile, Option<Connection>)> = {
            let fleet = self.fleet.read(cx);
            fleet.profiles().machines().iter().map(|profile| (profile.clone(), fleet.connected(&profile.id).map(|machine| machine.read(cx).connection().clone()))).collect()
        };
        let mut items: Vec<AnyElement> = Vec::new();
        for (profile, connection) in profiles {
            let expanded = !self.collapsed.contains(&profile.id);
            items.push(self.band(&profile, connection.as_ref(), expanded, &p, cx));
            let Some(Connection::Connected { projects, .. }) = connection else {
                continue;
            };
            if !expanded {
                continue;
            }
            let mut rows = Vec::new();
            if projects.is_empty() {
                rows.push(div().pl_3().py_2().text_sm().text_color(p.muted_foreground).child("No projects open").into_any_element());
            }
            for (ix, project) in projects.into_iter().enumerate() {
                rows.push(self.project_row(&profile.id, ix, project, &p, cx));
            }
            items.push(branch(rows, &p));
        }
        const ADD: &str = "Add remote code-code machine";
        let add = ui::icon_action("add-machine", Symbol::ADD, ADD, &p, cx.listener(|_, _, _, cx| cx.emit(Ask::AddMachine)));
        let header = ui::app_bar("projects-header", "Projects", add);
        let error = self.error.clone().map(|error| ui::note(error, p.danger, &p));
        let body = if items.is_empty() {
            let add = MaterialButton::new("add-first-machine").w_full().h(px(48.)).accessibility_label(ADD).child(ADD).on_click(cx.listener(|_, _, _, cx| cx.emit(Ask::AddMachine)));
            ui::page().child(div().text_color(p.muted_foreground).child("No machines yet. Add the computer code-code runs on, as you reach it with ssh.")).child(add)
        } else {
            v_flex().px(p.gutter).pt_2().pb_6().gap_2().children(items)
        };
        ui::screen("home", header, v_flex().children(error).child(body))
    }
}
