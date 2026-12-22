//! The global active-thread drawer. Reuse the host watches behind Projects,
//! including the machines whose project lists are collapsed.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use agent_chat_ui::active::{ActiveDot, DotState, dot, shown_dots};
use agent_chat_ui::chat::ThreadSearch;
use agent_chat_ui::store::AppStore;
use code_code_touch_kit::TOUCH_TARGET;
use gpui_kit::assets::IconName;
use gpui_kit::base::Sheet;
use gpui_kit::component::{Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    App, Context, DispatchPhase, ElementId, Entity, FocusHandle, FontWeight, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels, RenderOnce, Role,
    ScrollDelta, ScrollEvent, ScrollSource, SharedString, StatefulInteractiveElement as _, Styled as _, Task, TestSupportExt as _, TouchPhase, Window, canvas, deferred, div, px,
};
use gpui_kit_material::color::ColorRole;
use gpui_kit_material::components::{ButtonSize, IconButton, SCRIM_OPACITY, TileScale};
use gpui_kit_material::motion::{MotionToken, TokenTransitionState};
use gpui_kit_material::theme::color;
use gpui_kit_material::tokens::typography::rem;
use gpui_material_symbols::Symbol;
use loft_protocol::{Request, Response, ThreadId, ThreadWorkspace};

use super::{Phone, lead_folder, project::ProjectScreen, ui};
use crate::machine::Connection;
use crate::profiles::Place;

const ID: &str = "active-threads";
/// Include the strip just inside Android's system Back gesture.
const EDGE: Pixels = px(36.);
/// A quick flick commits in its direction even before the halfway point.
const FLING_PX_PER_SECOND: f32 = 400.;
const STOPPED: Duration = Duration::from_millis(110);

fn panel_width(window: &Window) -> Pixels {
    let insets = window.insets().effective();
    let available = window.viewport_size().width - insets.left - insets.right;
    rem(360.).to_pixels(window.rem_size()).min(available - px(56.)).max(px(0.))
}

struct Pan {
    last_move: Instant,
    velocity: Option<f32>,
    scrim_tap: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Grouping {
    #[default]
    List,
    Project,
    Machine,
}

struct Row {
    key: SharedString,
    title: SharedString,
    project: SharedString,
    state: DotState,
    revision: u64,
    touched_at_ms: i64,
}

struct HistoryRow {
    key: SharedString,
    title: SharedString,
    project: SharedString,
    updated: i64,
}

/// One batch per host. Replacing the task cancels reads for the old workspaces.
struct GitWatch {
    store: Entity<AppStore>,
    revisions: BTreeMap<ThreadId, u64>,
    files: BTreeMap<ThreadId, u32>,
    branches: BTreeMap<ThreadId, String>,
    _poll: Task<()>,
}

impl GitWatch {
    fn branch<'a>(&'a self, place: &'a Place, id: &ThreadId, cx: &'a App) -> Option<&'a str> {
        if let Some(branch) = self.branches.get(id) {
            return Some(branch);
        }
        // Older hosts send only counts. A zero count still identifies a Git checkout.
        self.files.get(id)?;
        let thread = self.store.read(cx).workspace.threads.iter().find(|thread| &thread.id == id)?;
        match (&thread.workspace, place) {
            (ThreadWorkspace::Local, Place::Project { project, .. }) if !project.detail.is_empty() => Some(&project.detail),
            (ThreadWorkspace::Local, _) => thread.seen_branch.as_deref(),
            (workspace, _) => workspace.branch(),
        }
    }

    fn poll(machine: String, cx: &mut Context<Phone>) -> Task<()> {
        cx.spawn(async move |phone, cx| {
            loop {
                let Ok(request) = phone.update(cx, |phone, cx| {
                    let watch = phone.drawer.git.get(&machine)?;
                    let client = watch.store.read(cx).client()?;
                    let thread_ids = watch.revisions.keys().cloned().collect();
                    Some((client, Request::CountThreadChanges { thread_ids }))
                }) else {
                    return;
                };
                if let Some((client, request)) = request
                    && let Ok(Response::ThreadChanges { changed_files, branches }) = client.request(request).await
                {
                    let _ = phone.update(cx, |phone, cx| {
                        if let Some(watch) = phone.drawer.git.get_mut(&machine) {
                            watch.files = changed_files;
                            watch.branches = branches;
                            cx.notify();
                        }
                    });
                }
                cx.background_executor().timer(Duration::from_secs(5)).await;
            }
        })
    }
}

#[derive(Default)]
pub(super) struct Drawer {
    pub(super) open: bool,
    pan: Option<Pan>,
    reveal: f32,
    motion: Option<TokenTransitionState<f32>>,
    focus: Option<FocusHandle>,
    previous: Option<FocusHandle>,
    grouping: Grouping,
    rows: Vec<Row>,
    // Keep the original indices for project and machine boundaries.
    order: Vec<usize>,
    history: Vec<HistoryRow>,
    search: Option<ThreadSearch>,
    git: HashMap<String, GitWatch>,
    // The host watch already visits each machine's projects together.
    projects: Vec<(usize, SharedString)>,
    machines: Vec<(usize, SharedString)>,
    targets: HashMap<SharedString, (Rc<Place>, ThreadId)>,
}

impl Drawer {
    #[cfg(test)]
    pub(super) fn omit_host_branches(&mut self) {
        for watch in self.git.values_mut() {
            watch.branches.clear();
        }
    }

    fn group(&mut self, machine: &str, title: String, place: Place, threads: Vec<ActiveDot>, history: Vec<ActiveDot>) {
        let title = SharedString::from(title);
        let place = Rc::new(place);
        let start = self.rows.len();
        for thread in threads {
            // A legacy thread in a shared folder can be listed by two projects.
            let key = SharedString::from(format!("{machine}/{}", thread.id.0));
            if self.targets.contains_key(&key) {
                let Some(index) = self.history.iter().position(|row| row.key == key) else {
                    continue;
                };
                self.history.swap_remove(index);
            }
            self.rows.push(Row { key: key.clone(), title: thread.title.into(), project: title.clone(), state: thread.state, revision: thread.workspace_revision, touched_at_ms: thread.touched_at_ms });
            self.targets.insert(key, (place.clone(), thread.id));
        }
        if self.rows.len() > start {
            self.projects.push((start, title.clone()));
        }
        for thread in history {
            let key = SharedString::from(format!("{machine}/{}", thread.id.0));
            if self.targets.contains_key(&key) {
                continue;
            }
            self.history.push(HistoryRow { key: key.clone(), title: thread.title.into(), project: title.clone(), updated: thread.touched_at_ms });
            self.targets.insert(key, (place.clone(), thread.id));
        }
    }

    pub(super) fn active(&self) -> bool {
        self.open || (self.pan.is_some() && self.reveal > 0.)
    }

    fn sections(&self) -> &[(usize, SharedString)] {
        match self.grouping {
            Grouping::List => &[],
            Grouping::Project => &self.projects,
            Grouping::Machine => &self.machines,
        }
    }

    /// Selection belongs to the current machine, even if another machine
    /// advertises the same thread ID.
    fn thread_order(&mut self, selected: Option<(&str, ThreadId)>) -> Vec<usize> {
        for row in &mut self.rows {
            let (place, id) = &self.targets[&row.key];
            row.state.shown = selected.as_ref().is_some_and(|(machine, thread)| *machine == place.machine() && thread == id);
        }
        let mut order: Vec<_> = (0..self.rows.len()).collect();
        order.sort_by_key(|&ix| {
            let row = &self.rows[ix];
            (!row.state.shown, std::cmp::Reverse(row.touched_at_ms))
        });
        order
    }

    /// The switch skips idle threads first when space runs out. Keep those
    /// behind the visible dots, preserving the order within each section.
    fn arrange_list(&mut self, order: Vec<usize>) {
        let states: Vec<_> = order.iter().map(|&ix| self.rows[ix].state).collect();
        let visible = shown_dots(&states);
        let mut rows = Vec::with_capacity(order.len());
        rows.extend(visible.iter().map(|&ix| order[ix]));
        rows.extend(order.into_iter().enumerate().filter_map(|(ix, row)| (!visible.contains(&ix)).then_some(row)));
        let sections = self.sections();
        if !sections.is_empty() {
            rows.sort_by_key(|ix| sections.partition_point(|(start, _)| start <= ix));
        }
        self.order = rows;
    }

    fn reveal(&mut self, window: &mut Window, cx: &mut App) -> f32 {
        if self.pan.is_none() {
            // Start the spring exactly where the finger left the panel.
            let motion = self.motion.get_or_insert_with(|| {
                let motion = TokenTransitionState::default();
                motion.follow(self.reveal, MotionToken::FastSpatial, window, cx);
                motion
            });
            let target = if self.open {
                1.
            } else {
                0.
            };
            self.reveal = motion.follow(target, MotionToken::FastSpatial, window, cx).clamp(0., 1.);
        }
        self.reveal
    }

    /// GPUI locks a touch pan to its starting axis. Its first scroll delta
    /// includes the travel up to that point. Momentum has no new start.
    fn swipe(&mut self, event: &ScrollEvent, window: &Window, cx: &mut App) -> bool {
        let ScrollDelta::Pixels(delta) = event.delta else {
            return false;
        };
        let width = panel_width(window);
        // A touch stopping momentum can start with zero delta, before GPUI
        // knows whether it will become a vertical scroll.
        if delta.y != px(0.) || width <= px(0.) {
            self.pan = None;
            return false;
        }
        let now = cx.background_executor().now();
        if event.touch_phase == TouchPhase::Started {
            if (self.reveal == 0. && delta.x < px(0.)) || (self.reveal == 1. && delta.x > px(0.)) {
                return false;
            }
            self.motion = None;
            // GPUI reports a tap that stops momentum as a zero-distance
            // pan instead of a click. A stationary tap outside still closes.
            let scrim_tap = self.open && event.position.x > window.insets().effective().left + width;
            self.pan = Some(Pan { last_move: now, velocity: None, scrim_tap });
        }
        let Some(pan) = &mut self.pan else {
            return false;
        };
        cx.stop_propagation();
        pan.scrim_tap &= delta.x == px(0.);
        self.reveal = (self.reveal + delta.x / width).clamp(0., 1.);
        let elapsed = now.duration_since(pan.last_move);
        match event.touch_phase {
            TouchPhase::Moved if delta.x != px(0.) => {
                // Smooth closely spaced samples without carrying velocity
                // across a pause or a change of direction.
                let dt = elapsed.as_secs_f32().max(0.008);
                let speed = f32::from(delta.x) / dt;
                let previous = pan.velocity.filter(|v| v.signum() == speed.signum()).unwrap_or(speed);
                pan.velocity = Some(previous + (speed - previous) * (dt / 0.05).min(1.));
                pan.last_move = now;
            }
            TouchPhase::Ended => {
                let fling = pan.velocity.filter(|v| elapsed <= STOPPED && v.abs() >= FLING_PX_PER_SECOND);
                self.open = !pan.scrim_tap && fling.map_or(self.reveal >= 0.5, |v| v > 0.);
                self.pan = None;
            }
            TouchPhase::Cancelled => self.pan = None,
            _ => {}
        }
        true
    }
}

impl Phone {
    /// The button and drawer share the same active rows. History and Git
    /// polling are only needed while the drawer is visible.
    pub(super) fn refresh_thread_switch(&mut self, cx: &mut Context<Self>) {
        let header = self.screens.last().and_then(|screen| {
            let project = screen.view.clone().downcast::<ProjectScreen>().ok()?;
            Some((screen.place.as_ref()?.machine(), project.read(cx).chat_view()?.clone()))
        });
        // The list still renders during the closing animation. Keep its indices
        // in sync if the host removes a thread before the drawer slides away.
        let open = self.drawer.active() || self.drawer.reveal > 0.;
        if !open && header.is_none() {
            return;
        }
        let fleet = self.fleet.read(cx);
        let agents = &self.home.read(cx).agents;
        let chats = fleet.chats().borrow();
        let drawer = &mut self.drawer;
        drawer.rows.clear();
        drawer.history.clear();
        drawer.projects.clear();
        drawer.machines.clear();
        drawer.targets.clear();
        let mut watches = Vec::new();
        for profile in fleet.profiles().machines() {
            let id = &profile.id;
            let Some(machine) = fleet.connected(id) else {
                continue;
            };
            let Connection::Connected { session, projects } = machine.read(cx).connection() else {
                continue;
            };
            let start = drawer.rows.len();
            for project in projects {
                let threads = agents.dots(id, Some(project), &project.dir, &chats, false, cx);
                let history = if open {
                    agents.history(id, Some(project), &project.dir, cx)
                } else {
                    Vec::new()
                };
                let place = Place::Project { machine: id.clone(), project: project.clone() };
                drawer.group(id, format!("{} · {}", project.name, profile.name), place, threads, history);
            }
            if let Some(home) = lead_folder(session) {
                let threads = agents.dots(id, None, Path::new(&home), &chats, false, cx);
                let history = if open {
                    agents.history(id, None, Path::new(&home), cx)
                } else {
                    Vec::new()
                };
                drawer.group(id, format!("Lead · {}", profile.name), Place::Lead { machine: id.clone(), home }, threads, history);
            }
            if open && drawer.rows.len() > start {
                drawer.machines.push((start, profile.name.clone().into()));
                if let Some(store) = agents.store(id) {
                    let revisions = drawer.rows[start..].iter()
                        .map(|row| (drawer.targets[&row.key].1.clone(), row.revision))
                        .collect();
                    watches.push((id.clone(), store.clone(), revisions));
                }
            }
        }
        drop(chats);
        let selected = header.as_ref().and_then(|(machine, view)| view.read(cx).shown_thread(cx).map(|id| (*machine, id)));
        let order = drawer.thread_order(selected);
        if let Some((machine, view)) = header {
            let dots = order.iter().map(|&ix| {
                let row = &drawer.rows[ix];
                let (place, id) = &drawer.targets[&row.key];
                ((place.machine() == machine).then(|| id.clone()), row.state)
            }).collect();
            view.update(cx, |view, cx| view.set_drawer_dots(dots, cx));
        }
        if !open {
            return;
        }
        drawer.arrange_list(order);
        drawer.history.sort_by(|a, b| b.updated.cmp(&a.updated).then_with(|| b.key.cmp(&a.key)));
        drawer.git.retain(|id, _| watches.iter().any(|(machine, ..)| machine == id));
        for (machine, store, revisions) in watches {
            if drawer.git.get(&machine).is_some_and(|watch| watch.store == store && watch.revisions == revisions) {
                continue;
            }
            let poll = GitWatch::poll(machine.clone(), cx);
            drawer.git.insert(machine, GitWatch { store, revisions, files: BTreeMap::new(), branches: BTreeMap::new(), _poll: poll });
        }
        cx.notify();
    }

    pub(super) fn open_drawer(&mut self, cx: &mut Context<Self>) {
        self.drawer.open = true;
        self.drawer.pan = None;
        self.leaving = None;
        self.refresh_thread_switch(cx);
    }

    pub(super) fn close_drawer(&mut self, cx: &mut Context<Self>) {
        self.drawer.open = false;
        self.drawer.pan = None;
        cx.notify();
    }

    fn select_thread(&mut self, key: &SharedString, window: &mut Window, cx: &mut Context<Self>) {
        if !self.drawer.open {
            return;
        }
        // A host update may have removed the thread since the press began.
        let Some((place, thread)) = self.drawer.targets.get(key).cloned() else {
            return;
        };
        self.show_thread((*place).clone(), thread, window, cx);
    }

    fn close_drawer_thread(&mut self, key: &SharedString, cx: &mut Context<Self>) {
        // The same key can already have moved to history since the press began.
        if !self.drawer.open || !self.drawer.rows.iter().any(|row| &row.key == key) {
            return;
        }
        let Some((place, thread)) = self.drawer.targets.get(key) else {
            return;
        };
        // Let the visible chat pick its next thread as it does from its own list.
        // For other projects the machine watch can close it without opening a chat.
        if let Some(screen) = self.screens.last()
            && screen.place.as_ref() == Some(place.as_ref())
            && let Ok(project) = screen.view.clone().downcast::<ProjectScreen>()
            && let Some(view) = project.read(cx).chat_view().cloned()
        {
            view.update(cx, |view, cx| view.close_active(thread, cx));
        } else if let Some(store) = self.home.read(cx).agents.store(place.machine()).cloned() {
            store.update(cx, |store, cx| store.close_active(thread, cx));
        }
    }

    pub(super) fn show_thread(&mut self, place: Place, thread: ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        self.close_drawer(cx);
        self.cancel_project_switch(cx);
        let existing = self.screens.iter().enumerate().rev().find_map(|(index, screen)| {
            if screen.place.as_ref() != Some(&place) {
                return None;
            }
            Some((index, screen.view.clone().downcast::<ProjectScreen>().ok()?))
        });
        let screen = if let Some((index, screen)) = existing {
            self.keep_screens(index + 1, cx);
            self.visited(cx);
            screen
        } else {
            self.restore(place.clone(), window, cx);
            let Some(top) = self.screens.last().filter(|screen| screen.place.as_ref() == Some(&place)) else {
                return;
            };
            let Ok(screen) = top.view.clone().downcast::<ProjectScreen>() else {
                return;
            };
            screen
        };
        screen.update(cx, |project, cx| project.open_thread(thread, window, cx));
    }

    pub(super) fn thread_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let reveal = self.drawer.reveal(window, cx);
        if !self.drawer.open && let Some(previous) = self.drawer.previous.take() {
            window.defer(cx, move |window, cx| previous.focus(window, cx));
        }
        if reveal == 0. && !self.drawer.active() {
            self.drawer.git.clear();
            self.drawer.search = None;
            self.drawer.history.clear();
            self.drawer.rows.clear();
            self.drawer.order.clear();
            self.drawer.targets.clear();
            return None;
        }
        let focus = self.drawer.focus.get_or_insert_with(|| cx.focus_handle()).clone();
        if self.drawer.open && self.drawer.previous.is_none() {
            self.drawer.previous = Some(window.focused(cx).unwrap_or_else(|| self.focus.clone()));
            let target = focus.clone();
            window.defer(cx, move |window, cx| target.focus(window, cx));
        }
        let phone = cx.entity().downgrade();
        let search = self.drawer.search.get_or_insert_with(|| ThreadSearch::new(window, cx, |phone| phone.drawer.search.as_mut()));
        let input = search.input().large();
        let scrollbar = search.scrollbar();
        let grouping = ui::icon_segments(
            "thread-grouping",
            "Group active threads by",
            self.drawer.grouping,
            [
                (Grouping::List, "threads-list", Symbol::LIST, "List all active threads"),
                (Grouping::Project, "threads-project", Symbol::FOLDER_OPEN, "Group by project"),
                (Grouping::Machine, "threads-machine", Symbol::COMPUTER, "Group by machine"),
            ],
            cx.listener(|phone, mode: &Grouping, _, cx| {
                phone.drawer.grouping = *mode;
                phone.refresh_thread_switch(cx);
            }),
        );
        // MaterialSideSheet only accepts open/closed. Use its GPUI sheet
        // host directly so the surface and scrim share the finger's progress.
        let width = panel_width(window);
        let insets = window.insets().effective();
        let size = window.viewport_size();
        let scrim = div()
            .absolute().inset_0().occlude()
            .bg(color(ColorRole::SCRIM).opacity(SCRIM_OPACITY * reveal))
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                let _ = phone.update(cx, |phone, cx| phone.close_drawer(cx));
            });
        let panel = v_flex()
            .id("thread-drawer-panel").role(Role::Dialog).aria_label("Threads").test_support()
            .absolute().top_0().bottom_0().left(width * (reveal - 1.)).w(width)
            .overflow_hidden().occlude().rounded_r(px(16.))
            .bg(color(ColorRole::SURFACE_CONTAINER_LOW))
            .child(div().id("drawer-search").test_support().flex_none().px(px(12.)).pt(px(12.)).child(input))
            .child(h_flex().flex_none().items_center().px(px(12.)).py(px(8.)).gap(px(8.))
                .child(div().flex_1().min_w_0().truncate().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child("Active threads"))
                .child(grouping))
            .child(ThreadList(cx.entity()))
            .child(scrollbar);
        let sheet = Sheet::new(cx)
            .focus_handle(focus)
            .overlay_interactive(false)
            .overlay(scrim)
            .surface(panel)
            .left(insets.left).top(insets.top)
            .w(size.width - insets.left - insets.right)
            .h((size.height - insets.top - insets.bottom).max(px(0.)))
            .overflow_hidden();
        Some(deferred(gpui_kit_material::scope::current_scope(sheet)).with_priority(10))
    }

    /// Listen in capture so a chat, file or terminal cannot swallow the edge
    /// swipe. GPUI still owns tap, long press and vertical scrolling.
    pub(super) fn edge_swipe(&self, banner_height: Pixels, cx: &Context<Self>) -> impl IntoElement + use<> {
        let phone = cx.entity().downgrade();
        let reveal = self.drawer.reveal;
        let tracking = self.drawer.open || self.drawer.pan.is_some();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture || event.source != ScrollSource::Touch {
                        return;
                    }
                    // Even a stationary touch that stops momentum belongs to
                    // the banner above the drawer, not to the drawer scrim.
                    if event.position.y < window.insets().effective().top + banner_height {
                        return;
                    }
                    // A second drag can catch a closing panel where it is.
                    if !tracking && event.position.x > window.insets().effective().left + EDGE.max(panel_width(window) * reveal) {
                        return;
                    }
                    if window.has_active_dialog(cx) || code_code_touch_kit::has_bottom_sheet(window, cx) {
                        return;
                    }
                    let _ = phone.update(cx, |phone, cx| {
                        let was_active = phone.drawer.active();
                        if phone.drawer.swipe(event, window, cx) {
                            if !was_active && phone.drawer.active() {
                                phone.leaving = None;
                                phone.refresh_thread_switch(cx);
                            } else {
                                cx.notify();
                            }
                        }
                    });
                });
            },
        )
        .absolute()
        .inset_0()
    }
}

/// The list stays mounted during a drag and its settling animation.
#[derive(IntoElement)]
struct ThreadList(Entity<Phone>);

impl RenderOnce for ThreadList {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let drawer = &self.0.read(cx).drawer;
        let palette = agent_chat_ui::theme::Palette::of(cx);
        let search = drawer.search.as_ref().expect("mounted drawer has search");
        let query = search.query(cx);
        let mut list = v_flex()
            .id(("active-thread-list", drawer.grouping as usize))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(search.scroll())
            .restrict_scroll_to_axis()
            .px(px(8.))
            .pb(px(12.));
        let mut sections = drawer.sections().iter().peekable();
        let mut pending_heading = None;
        let mut has_active = false;
        for (index, &ix) in drawer.order.iter().enumerate() {
            let row = &drawer.rows[ix];
            if let Some((_, heading)) = sections.next_if(|(at, _)| *at == index) {
                pending_heading = Some(heading);
            }
            if !ThreadSearch::matches(&query, &row.title, &row.project) {
                continue;
            }
            has_active = true;
            if let Some(heading) = pending_heading.take() {
                list = list.child(
                    div()
                        .id(("thread-section", index))
                        .role(Role::Heading)
                        .aria_label(heading.clone())
                        .test_support()
                        .flex_none()
                        .px(px(12.)).pt(px(12.)).pb(px(4.))
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(palette.muted_foreground)
                        .truncate()
                        .child(heading.clone()),
                );
            }
            let key = row.key.clone();
            let id = ElementId::NamedChild(ElementId::from(ID).into(), key.clone());
            let phone = self.0.downgrade();
            let (place, thread) = &drawer.targets[&key];
            let watch = drawer.git.get(place.machine());
            let branch = watch.and_then(|watch| watch.branch(place, thread, cx)).unwrap_or("—");
            let count = watch.and_then(|watch| watch.files.get(thread));
            let changes = match count {
                Some(1) => "1 file changed".to_owned(),
                Some(n) => format!("{n} files changed"),
                None => "—".to_owned(),
            };
            let details = format!("{branch}, {changes}");
            let description = match row.state.word() {
                Some(status) => format!("{status}, {details}"),
                None => details,
            };
            let open = TileScale::Compact
                .button(id, [true; 4])
                .accessibility_label(row.title.clone())
                .aria_description(description)
                .aria_selected(row.state.shown)
                .min_h(px(60.)).h(px(60.)).flex_1().min_w_0()
                .py_0().pl(px(12.)).pr(px(4.)).gap(px(12.))
                .rounded_full()
                .bg(gpui_kit::transparent_black())
                .child(dot(row.state, &palette))
                .child(v_flex().min_w_0().flex_1().gap(px(2.))
                    .child(div().id(("drawer-title", index)).test_support().truncate().text_size(px(14.)).child(row.title.clone()))
                    .child(h_flex().gap(px(8.)).text_size(px(12.)).text_color(palette.muted_foreground)
                        .child(div().id(("drawer-branch", index)).test_support().min_w_0().flex_1().truncate().child(branch.to_owned()))
                        .child(h_flex().id(("drawer-changes", index)).test_support().flex_none().items_center().gap(px(4.))
                            .child(Icon::new(IconName::GitCompare).xsmall())
                            .child(count.map_or_else(|| "—".to_owned(), u32::to_string)))))
                .on_click(move |_, window, cx| {
                    let _ = phone.update(cx, |phone, cx| phone.select_thread(&key, window, cx));
                });
            let phone = self.0.downgrade();
            let key = row.key.clone();
            let close_id = ElementId::NamedChild(ElementId::from("drawer-close-thread").into(), key.clone());
            let close = IconButton::new(close_id, Symbol::CLOSE, format!("Close thread {}", row.title))
                .button_size(ButtonSize::ExtraSmall).size(TOUCH_TARGET).min_h(TOUCH_TARGET).flex_none()
                .on_click(move |_, _, cx| {
                    let _ = phone.update(cx, |phone, cx| phone.close_drawer_thread(&key, cx));
                });
            let background = if row.state.shown {
                palette.selected
            } else {
                gpui_kit::transparent_black()
            };
            list = list.child(h_flex().flex_none().items_center().rounded_full().bg(background).child(open).child(close));
        }
        let mut history = drawer.history.iter().filter(|row| ThreadSearch::matches(&query, &row.title, &row.project)).peekable();
        if history.peek().is_none() {
            if !has_active {
                list = list.child(ui::note("No threads found", palette.muted_foreground, &super::colors::Palette::of(cx)));
            }
            return list;
        }
        list = list.child(ui::section("Closed threads", &super::colors::Palette::of(cx)).flex_none());
        for row in history.by_ref().take(search.limit()) {
            let phone = self.0.downgrade();
            let key = row.key.clone();
            let id = ElementId::NamedChild(ElementId::from("closed-threads").into(), key.clone());
            list = list.child(
                TileScale::Compact.button(id, [true; 4])
                    .accessibility_label(row.title.clone()).aria_description(row.project.clone())
                    .h(px(60.)).flex_none().py_0().px(px(12.)).gap(px(12.)).rounded_full()
                    .bg(gpui_kit::transparent_black())
                    .child(Icon::new(IconName::Clock).small().text_color(palette.muted_foreground))
                    .child(v_flex().min_w_0().flex_1().gap(px(2.))
                        .child(div().truncate().text_size(px(14.)).child(row.title.clone()))
                        .child(div().truncate().text_size(px(12.)).text_color(palette.muted_foreground).child(row.project.clone())))
                    .on_click(move |_, window, cx| {
                        let _ = phone.update(cx, |phone, cx| phone.select_thread(&key, window, cx));
                    }),
            );
        }
        if history.next().is_some() {
            let phone = self.0.downgrade();
            list = list.child(TileScale::Compact.button("drawer-load-more", [true; 4])
                .accessibility_label("Load more").flex_none().h(px(48.)).justify_center().rounded_full()
                .child("Load more")
                .on_click(move |_, _, cx| {
                    let _ = phone.update(cx, |phone, cx| {
                        if let Some(search) = &mut phone.drawer.search {
                            search.load_more();
                            cx.notify();
                        }
                    });
                }));
        }
        list
    }
}
