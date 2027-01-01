//! The global active-thread drawer. Reuse the host watches behind Projects,
//! including the machines whose project lists are collapsed.

mod gesture;
mod git;
mod list;

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use agent_chat_ui::active::{ActiveDot, shown_dots};
use agent_chat_ui::chat::ThreadSearch;
use agent_chat_ui::closing::ThreadClose;
use agent_chat_ui::renaming::ThreadRename;
use code_code_core::machine_name::through_all;
use gpui_kit::base::Sheet;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, Context, FocusHandle, FontWeight, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, deferred, div, px,
};
use gpui_kit_material::color::ColorRole;
use gpui_kit_material::components::SCRIM_OPACITY;
use gpui_kit_material::theme::color;
use gpui_material_symbols::Symbol;

use self::gesture::{Slide, panel_width};
use self::git::GitWatch;
use self::list::ThreadList;
use super::agents::{AgentWatch, MachineChat};
use super::closing::ChatCloser;
use super::{Phone, ui};
use crate::chats::ChatKey;

/// What the active threads are listed under.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Grouping {
    #[default]
    List,
    Project,
    Machine,
}

/// A thread of a chat of one of the machines online.
struct Row {
    /// Tells it apart from the threads of the other machines too.
    key: SharedString,
    thread: ActiveDot,
    chat: Rc<MachineChat>,
    /// Where its machine comes among those online, and its chat among the machine's.
    position: (usize, usize),
}

impl Row {
    fn new(thread: ActiveDot, chat: Rc<MachineChat>, position: (usize, usize)) -> Self {
        Self { key: format!("{}/{}", chat.key.machine, thread.id.0).into(), thread, chat, position }
    }

    /// The profile id of its machine.
    fn machine(&self) -> &str {
        &self.chat.key.machine
    }

    /// How many machines its machine is reached through.
    fn hops(&self) -> usize {
        through_all(self.machine()).count()
    }
}

/// Active threads listed together, under a heading when they are grouped.
struct Section {
    heading: Option<SharedString>,
    rows: Vec<Row>,
}

#[derive(Default)]
pub(super) struct Drawer {
    slide: Slide,
    focus: Option<FocusHandle>,
    /// What had the focus before the drawer opened.
    previous: Option<FocusHandle>,
    grouping: Grouping,
    active: Vec<Section>,
    /// The threads active no longer, the latest first.
    closed: Vec<Row>,
    /// The names of the machines whose threads are to come.
    loading: Vec<SharedString>,
    search: Option<ThreadSearch>,
    /// By the machine's profile id.
    git: HashMap<String, GitWatch>,
}

impl Drawer {
    #[cfg(test)]
    pub(super) fn omit_host_branches(&mut self) {
        for watch in self.git.values_mut() {
            watch.omit_branches();
        }
    }

    #[cfg(test)]
    pub(super) fn is_open(&self) -> bool {
        self.slide.is_open()
    }

    /// Whether the user has it out: open, or dragged from the edge.
    pub(super) fn active(&self) -> bool {
        self.slide.active()
    }

    /// The active thread `key`, while it is one.
    fn active_thread(&self, key: &SharedString) -> Option<&Row> {
        self.active.iter().flat_map(|section| &section.rows).find(|row| &row.key == key)
    }

    /// The thread `key`, active or closed, while it is listed.
    fn thread(&self, key: &SharedString) -> Option<&Row> {
        self.active_thread(key).or_else(|| self.closed.iter().find(|row| &row.key == key))
    }

    /// Forget what it listed, once it slid away.
    fn clear(&mut self) {
        self.git.clear();
        self.search = None;
        self.active.clear();
        self.closed.clear();
        self.loading.clear();
    }
}

/// Each thread of `rows` once: a machine reached in several ways lists its threads by each
/// of them, and two projects can list a legacy thread of a folder they share. The one shown
/// stays as the user opened it, the others go by the shortest way to their machine.
fn distinct(mut rows: Vec<Row>) -> Vec<Row> {
    rows.sort_by_key(|row| (!row.thread.state.shown, row.hops()));
    let mut seen = HashSet::new();
    rows.retain(|row| seen.insert(row.thread.id.clone()));
    rows
}

/// The threads of `rows`, as the button's dots come: the one shown first, then the
/// others, the latest first, under the headings of `grouping`.
fn sections(rows: Vec<Row>, grouping: Grouping) -> Vec<Section> {
    let mut sections = BTreeMap::new();
    for row in dots_first(rows) {
        let (group, heading) = match grouping {
            Grouping::List => ((0, 0), None),
            Grouping::Project => (row.position, Some(&row.chat.title)),
            Grouping::Machine => ((row.position.0, 0), Some(&row.chat.machine)),
        };
        let heading = heading.map(SharedString::from);
        sections.entry(group).or_insert_with(|| Section { heading, rows: Vec::new() }).rows.push(row);
    }
    sections.into_values().collect()
}

/// The switch skips idle threads first when space runs out. Keep those
/// behind the visible dots, preserving the order within each section.
fn dots_first(rows: Vec<Row>) -> impl Iterator<Item = Row> {
    let states: Vec<_> = rows.iter().map(|row| row.thread.state).collect();
    let visible = shown_dots(&states);
    let (dots, others): (Vec<_>, Vec<_>) = rows.into_iter().enumerate().partition(|(ix, _)| visible.contains(ix));
    dots.into_iter().chain(others).map(|(_, row)| row)
}

impl Phone {
    /// The button and drawer share the same active rows. History and Git
    /// polling are only needed while the drawer is visible.
    pub(super) fn refresh_thread_switch(&mut self, cx: &mut Context<Self>) {
        let chat = self.shown_chat(cx).map(|(place, chat)| (place.machine().to_owned(), chat));
        let home = self.shown_home();
        let listed = self.drawer.slide.visible();
        if !listed && chat.is_none() && home.is_none() {
            return;
        }
        let mut active = self.thread_rows(AgentWatch::active, cx);
        // Selection belongs to the current machine, even if another machine
        // advertises the same thread ID.
        let selected = chat.as_ref().and_then(|(machine, chat)| Some((machine, chat.read(cx).shown_thread(cx)?)));
        for row in &mut active {
            row.thread.state.shown = selected.as_ref().is_some_and(|(machine, thread)| *machine == row.machine() && *thread == row.thread.id);
        }
        let mut active = distinct(active);
        active.sort_by_key(|row| (!row.thread.state.shown, Reverse(row.thread.touched_at_ms)));
        if let Some((machine, chat)) = &chat {
            let dots = active.iter().map(|row| ((row.machine() == machine).then(|| row.thread.id.clone()), row.thread.state)).collect();
            let loading = self.agents.read(cx).loading(cx).any(|loading| loading.id() == machine);
            chat.update(cx, |chat, cx| chat.set_drawer_dots(dots, loading, cx));
        }
        let loading: Vec<_> = self.agents.read(cx).loading(cx).filter(|machine| !machine.stays_away()).map(|machine| SharedString::from(machine.name())).collect();
        if let Some(home) = &home {
            let dots = active.iter().map(|row| row.thread.state).collect();
            home.update(cx, |home, cx| home.set_thread_dots(dots, !loading.is_empty(), cx));
        }
        if !listed {
            return;
        }
        let mut closed = distinct(self.thread_rows(AgentWatch::history, cx));
        closed.retain(|row| !active.iter().any(|active| active.thread.id == row.thread.id));
        closed.sort_by(|a, b| b.thread.touched_at_ms.cmp(&a.thread.touched_at_ms).then_with(|| b.key.cmp(&a.key)));
        self.watch_git(&active, cx);
        self.drawer.active = sections(active, self.drawer.grouping);
        self.drawer.closed = closed;
        self.drawer.loading = loading;
        cx.notify();
    }

    /// The threads `listed` gives of each chat of the machines online, one more than once
    /// when several list it ([`distinct`]).
    fn thread_rows(&self, listed: fn(&AgentWatch, &ChatKey, &App) -> Vec<ActiveDot>, cx: &App) -> Vec<Row> {
        let agents = self.agents.read(cx);
        let mut rows = Vec::new();
        for (machine_ix, machine) in self.fleet.read(cx).online(cx).enumerate() {
            for (chat_ix, chat) in MachineChat::all(machine).into_iter().enumerate() {
                let chat = Rc::new(chat);
                rows.extend(listed(agents, &chat.key, cx).into_iter().map(|thread| Row::new(thread, chat.clone(), (machine_ix, chat_ix))));
            }
        }
        rows
    }

    pub(super) fn open_drawer(&mut self, cx: &mut Context<Self>) {
        self.drawer.slide.set_open(true);
        self.leaving = None;
        self.refresh_thread_switch(cx);
    }

    pub(super) fn close_drawer(&mut self, cx: &mut Context<Self>) {
        self.drawer.slide.set_open(false);
        cx.notify();
    }

    fn select_thread(&mut self, key: &SharedString, window: &mut Window, cx: &mut Context<Self>) {
        if !self.drawer.slide.is_open() {
            return;
        }
        // A host update may have removed the thread since the press began.
        let Some(row) = self.drawer.thread(key) else {
            return;
        };
        self.show_thread(row.chat.place.clone(), row.thread.id.clone(), window, cx);
    }

    fn close_drawer_thread(&mut self, key: &SharedString, window: &mut Window, cx: &mut Context<Self>) {
        // The same key can already have moved to history since the press began.
        let Some(row) = self.drawer.active_thread(key).filter(|_| self.drawer.slide.is_open()) else {
            return;
        };
        // Let the visible chat pick its next thread as it does from its own list.
        // For other projects the machine watch can close it without opening a chat.
        if let Some((_, view)) = self.shown_chat(cx).filter(|(place, _)| place.is(&row.chat.place)) {
            view.update(cx, |view, cx| view.close_active(&row.thread.id, window, cx));
        } else if let Some(store) = self.agents.read(cx).store(row.machine()).cloned()
            && let Some(machine) = self.fleet.update(cx, |fleet, cx| fleet.machine(row.machine(), cx))
        {
            let closer = ChatCloser::new(machine.downgrade(), row.chat.project());
            ThreadClose::new(store, Rc::new(closer), row.thread.id.clone()).ask(window, cx);
        }
    }

    /// Ask for a new title of the thread `key`, active or closed; the watch of its machine
    /// renames it without opening its chat.
    fn rename_drawer_thread(&mut self, key: &SharedString, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.drawer.thread(key) else {
            return;
        };
        if let Some(store) = self.agents.read(cx).store(row.machine()) {
            ThreadRename::new(store.clone(), row.thread.id.clone()).ask(window, cx);
        }
    }

    pub(super) fn thread_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let reveal = self.drawer.slide.follow(window, cx);
        if !self.drawer.slide.is_open() && let Some(previous) = self.drawer.previous.take() {
            window.defer(cx, move |window, cx| previous.focus(window, cx));
        }
        if !self.drawer.slide.visible() {
            self.drawer.clear();
            return None;
        }
        let focus = self.drawer.focus.get_or_insert_with(|| cx.focus_handle()).clone();
        if self.drawer.slide.is_open() && self.drawer.previous.is_none() {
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
}
