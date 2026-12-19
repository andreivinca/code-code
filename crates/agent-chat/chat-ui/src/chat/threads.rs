// Written for agent-chat, after the thread list of Agentloft's sidebar (crates/loft-ui/src/workspace.rs: `render_sidebar`, `thread_row`), Apache-2.0, at 3a35dcf: a search row like the panels' headers of the program it is in, a row that starts a new thread, then the threads of the window's folder with the newest first, each row with its agent, title, state, how many files it changed where it works and (for a window with no folder) project, and the connection at the foot only while it is not up.
//! The window's list of threads. It is shown when the window opens and
//! from the chat's Threads button; a new thread or a row opens the chat.
//! While it shows, the host counts again every [`CHANGES_POLL`] how many
//! files each thread changed in the folder it works in.

mod phone;

use super::{ChatView, ListTitle};
use crate::brand::agent_logo;
use crate::press::ClaimsPress as _;
use crate::spinner::Spinner;
use crate::store::{ConnState, request_in};
use crate::theme::{Palette, relative_time};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, Div, FontWeight, Stateful, Task, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use loft_protocol::{Project, Request, Response, Thread, ThreadId, ThreadStatus};
use std::collections::BTreeMap;
use std::time::Duration;

/// The size of the list's title, when the program that shows the chat gives it one.
const LIST_TITLE_SIZE: gpui_kit::Pixels = px(18.);

/// How often the list has the files its threads changed counted again, while it shows.
const CHANGES_POLL: Duration = Duration::from_secs(10);

/// How many files the listed threads changed where they work, as the host last
/// counted them while the list showed.
#[derive(Default)]
pub(super) struct ListedChanges {
    /// By thread, those of the threads working in a Git checkout (0 when it has no
    /// changes); the others are left out.
    counts: BTreeMap<ThreadId, u32>,
    /// A count is on its way.
    counting: bool,
    /// The list was drawn since the host was last asked: it shows.
    drawn: bool,
    /// The threads the host was last asked about, each with the revision of where it
    /// worked then: when the list shows others, or one of them moved, they are counted
    /// at once.
    asked_for: Vec<(ThreadId, u64)>,
}

/// What the window shows: the list of threads, or the chat of one.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum Screen {
    Threads,
    Chat,
}

/// What the host is asked to count of `threads`: each, with the revision of where it
/// works.
fn asked_for(threads: &[Thread]) -> Vec<(ThreadId, u64)> {
    threads.iter().map(|thread| (thread.id.clone(), thread.workspace_revision)).collect()
}

/// The title a thread's row shows: an unsent draft names a new thread until it has a
/// real title.
pub(crate) fn row_title(thread: &Thread) -> String {
    match thread.draft_text() {
        Some(draft) if !thread.is_started() && thread.title == "New thread" => {
            draft.lines().next().unwrap_or(draft).trim().to_owned()
        }
        _ => thread.title.clone(),
    }
}

/// Up to two letters standing for a project: "acme-landing" → "AL".
fn initials(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let letters: String = match words.as_slice() {
        [] => "?".into(),
        [one] => one.chars().take(2).collect(),
        [first, second, ..] => first.chars().take(1).chain(second.chars().take(1)).collect(),
    };
    letters.to_uppercase()
}

/// "4m", "1h 12m": short enough for a row.
fn short_duration(ms: i64) -> String {
    let secs = ms.max(0) / 1000;
    match secs {
        0..60 => format!("{secs}s"),
        60..3600 => format!("{}m", secs / 60),
        _ => format!("{}h {}m", secs / 3600, (secs % 3600) / 60),
    }
}

/// The threads to list, newest first: not archived, not a fork's side
/// thread, started (or holding a draft), and matching the search.
fn listed<'a>(threads: &'a [Thread], projects: &[Project], query: &str) -> Vec<&'a Thread> {
    let query = query.trim().to_lowercase();
    let mut rows: Vec<&Thread> = threads
        .iter()
        .filter(|t| t.status != ThreadStatus::Archived && t.parent.is_none())
        .filter(|t| t.is_started() || t.draft_text().is_some())
        .filter(|t| {
            query.is_empty()
                || t.title.to_lowercase().contains(&query)
                || projects
                    .iter()
                    .find(|p| p.id == t.project_id)
                    .is_some_and(|p| p.name.to_lowercase().contains(&query))
        })
        .collect();
    rows.sort_by_key(|t| std::cmp::Reverse(t.updated_at_ms));
    rows
}

/// The threads the list shows, and what their rows say of each.
struct Listing<'a> {
    /// The active threads, the latest to become active first; none while searching.
    on_top: Vec<&'a Thread>,
    /// The other threads, newest first; while searching, all those found.
    rest: Vec<&'a Thread>,
    projects: &'a [Project],
    /// Whether the window lists one folder's threads.
    one_folder: bool,
    /// The thread whose chat the window shows, or showed last.
    selected: Option<ThreadId>,
    /// The threads open in an agent.
    active: Vec<ThreadId>,
    searching: bool,
}

impl Listing<'_> {
    /// The project a row of `thread` names.
    fn project(&self, thread: &Thread) -> Option<&Project> {
        // In one folder every row's project is the same: not named.
        self.projects
            .iter()
            .find(|pr| pr.id == thread.project_id)
            .filter(|_| !self.one_folder)
    }

    fn is_selected(&self, thread: &Thread) -> bool {
        self.selected.as_ref() == Some(&thread.id)
    }

    fn is_active(&self, thread: &Thread) -> bool {
        self.active.contains(&thread.id)
    }

    /// Whether a search found no thread.
    fn none_match(&self) -> bool {
        self.searching && self.rest.is_empty()
    }
}

/// A line saying the host is being reached, or reached again; nothing while
/// connected, which goes without saying.
fn connection_trouble(
    conn: &ConnState,
    remote: Option<&str>,
    p: &Palette,
) -> Option<AnyElement> {
    let (dot, status) = match (conn, remote) {
        (ConnState::Connected, _) => return None,
        (ConnState::Connecting, None) => (p.warning, "Connecting…".to_owned()),
        (ConnState::Disconnected(_), None) => (p.danger, "Reconnecting…".to_owned()),
        (ConnState::Connecting, Some(host)) => (p.warning, format!("Connecting to {host}…")),
        (ConnState::Disconnected(_), Some(host)) => (p.danger, format!("Reconnecting to {host}…")),
    };
    Some(
        h_flex()
            .flex_none()
            .h(px(32.))
            .px_4()
            .gap_2()
            .items_center()
            .border_t_1()
            .border_color(p.border)
            .text_xs()
            .text_color(p.muted_foreground)
            .child(div().size(px(7.)).rounded_full().bg(dot))
            .child(status)
            .into_any_element(),
    )
}

fn now_ms() -> i64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

impl ChatView {
    /// Show `thread` in the chat, as its row does; also for the program the
    /// chat is in, to open a thread it names.
    pub fn open_listed(&mut self, thread: loft_protocol::ThreadId, cx: &mut Context<Self>) {
        self.store
            .update(cx, |store, cx| store.select_thread(thread, cx));
        self.screen = Screen::Chat;
        cx.notify();
    }

    /// Reveal the conversation already presented by the IDE, without a second selection.
    pub fn reveal_presented(&mut self, thread: loft_protocol::ThreadId, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| store.reveal_presented(thread, cx));
        self.screen = Screen::Chat;
        cx.notify();
    }

    /// Start a new thread and show its chat; also for the program the chat is in.
    pub fn start_new(&mut self, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| store.new_thread(cx));
        self.screen = Screen::Chat;
        cx.notify();
    }

    /// The thread whose chat the window shows; `None` while it shows the list
    /// of threads, or a new thread not started yet.
    pub fn shown_thread(&self, cx: &gpui_kit::App) -> Option<loft_protocol::ThreadId> {
        match self.screen {
            Screen::Threads => None,
            Screen::Chat => self.store.read(cx).selected.clone(),
        }
    }

    /// Back to the list: from the chat's Threads button, or from the program
    /// that shows the chat (a phone's Back). Its threads are counted again once it
    /// is drawn.
    pub fn show_threads(&mut self, cx: &mut Context<Self>) {
        self.screen = Screen::Threads;
        self.listed_changes.asked_for.clear();
        cx.notify();
    }

    /// Have the files the listed threads changed counted every [`CHANGES_POLL`], while
    /// the view lives, whenever the list was drawn since the last count.
    pub(super) fn poll_listed_changes(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(CHANGES_POLL).await;
                if this.update(cx, |view, cx| view.count_listed_changes(cx)).is_err() {
                    break;
                }
            }
        })
    }

    /// The list is drawn with `threads`: have them counted at once when they are not
    /// those last counted (the store just reached the host, say, or one moved).
    fn drawn_with(&mut self, threads: &[Thread], cx: &mut Context<Self>) {
        self.listed_changes.drawn = true;
        if !self.listed_changes.counting && asked_for(threads) != self.listed_changes.asked_for {
            let this = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = this.update(cx, |view, cx| view.count_listed_changes(cx));
            });
        }
    }

    /// Ask the host how many files the listed threads changed, unless the list
    /// wasn't drawn since it was last asked, the host isn't reached or a count is on its
    /// way. What it answers of a thread that moved since is left out.
    fn count_listed_changes(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let shown = self.screen == Screen::Threads && self.listed_changes.drawn;
        if !shown || store.conn != ConnState::Connected || self.listed_changes.counting {
            return;
        }
        let listed: Vec<Thread> = store.listed_threads().cloned().collect();
        let asked = asked_for(&listed);
        let thread_ids = asked.iter().map(|(id, _)| id.clone()).collect();
        self.listed_changes.asked_for = asked.clone();
        self.listed_changes.counting = true;
        self.listed_changes.drawn = false;
        let request = Request::CountThreadChanges { thread_ids };
        request_in(&self.store, request, cx, move |view: &mut Self, result, cx| {
            view.listed_changes.counting = false;
            if let Ok(Response::ThreadChanges { changed_files, .. }) = result {
                let store = view.store.read(cx);
                let unmoved = |id: &ThreadId| {
                    let now = store.listed_threads().find(|thread| &thread.id == id);
                    now.is_some_and(|thread| asked.contains(&(thread.id.clone(), thread.workspace_revision)))
                };
                view.listed_changes.counts = changed_files.into_iter().filter(|(id, _)| unmoved(id)).collect();
            }
            cx.notify();
        });
    }

    /// How many files `thread` changed where it works, for its row, as the host last
    /// counted them: their count after the changes' icon, which says it when hovered;
    /// `None` when it changed none, or they were not counted.
    pub(super) fn changes_mark(&self, thread: &Thread, p: &Palette) -> Option<Stateful<Div>> {
        let count = *self.listed_changes.counts.get(&thread.id).filter(|count| **count > 0)?;
        let says = match count {
            1 => "1 file changed".to_owned(),
            _ => format!("{count} files changed"),
        };
        let mark = h_flex()
            .id(SharedString::from(format!("thread-changes-{}", thread.id)))
            .flex_none()
            .gap_1()
            .items_center()
            .text_color(p.muted_foreground)
            .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(says.clone()).build(window, cx))
            .child(Icon::new(IconName::GitCompare).xsmall())
            .child(count.to_string());
        Some(mark)
    }

    /// The row of `thread`; an active one ends with a button that closes it.
    fn thread_row(
        &self,
        thread: &Thread,
        project: Option<&Project>,
        selected: bool,
        active: bool,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = thread.id.clone();
        let close_id = thread.id.clone();
        let trailing: AnyElement = match thread.status {
            ThreadStatus::Running => h_flex()
                .gap_1()
                .items_center()
                .text_xs()
                .text_color(p.accent)
                .child(Spinner::new().xsmall().color(p.accent))
                .child(format!(
                    "Working {}",
                    short_duration(now_ms() - thread.updated_at_ms)
                ))
                .into_any_element(),
            ThreadStatus::WaitingApproval => div()
                .px_1p5()
                .rounded(px(5.))
                .bg(p.warning_soft)
                .text_xs()
                .text_color(p.warning)
                .child("Approve")
                .into_any_element(),
            ThreadStatus::Error => Icon::new(IconName::CircleAlert)
                .xsmall()
                .text_color(p.danger)
                .into_any_element(),
            _ if !thread.is_started() => h_flex()
                .gap_1()
                .items_center()
                .text_xs()
                .text_color(p.faint_foreground)
                .child(Icon::new(IconName::SquarePen).xsmall())
                .child("Draft")
                .into_any_element(),
            _ => div()
                .text_xs()
                .text_color(p.faint_foreground)
                .child(relative_time(thread.updated_at_ms))
                .into_any_element(),
        };
        let title = row_title(thread);
        let changes = self.changes_mark(thread, p).map(|mark| mark.text_xs().test_support());
        let close = active.then(|| {
            div()
                .id(SharedString::from(format!("close-thread-{}", thread.id)))
                .flex_none()
                .size(px(22.))
                .rounded(px(5.))
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.faint_foreground)
                .hover(|d| d.bg(p.hover).text_color(p.foreground))
                .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Close the thread").build(window, cx))
                .child(Icon::new(IconName::Close).xsmall())
                .claims_press()
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.close_active(&close_id, cx);
                }))
        });
        h_flex()
            .id(SharedString::from(format!("thread-{}", thread.id)))
            .gap_3()
            .items_center()
            .px_3()
            .py_2()
            .rounded(px(8.))
            .cursor_pointer()
            .when(selected, |d| d.bg(p.selected))
            .hover(|d| d.bg(p.hover))
            .child(div().flex_none().child(agent_logo(thread.harness.as_str(), px(16.), p)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(title),
                    )
                    .children(project.map(|pr| {
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .text_xs()
                            .text_color(p.muted_foreground)
                            .child(
                                div()
                                    .flex_none()
                                    .size(px(16.))
                                    .rounded(px(4.))
                                    .bg(p.accent_soft)
                                    .text_color(p.accent)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(8.))
                                    .font_weight(FontWeight::BOLD)
                                    .child(initials(&pr.name)),
                            )
                            .child(div().truncate().child(pr.name.clone()))
                    })),
            )
            .children(changes)
            .child(div().flex_none().child(trailing))
            .children(close)
            .claims_press()
            .on_click(cx.listener(move |this, _, _, cx| this.open_listed(id.clone(), cx)))
            .test_support()
            .into_any_element()
    }

    /// The list of threads, with its search, a button for a new thread and
    /// the connection at the foot.
    pub(super) fn render_threads(
        &mut self,
        p: &Palette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let query = self.search.read(cx).value().to_string();
        let (threads, projects, conn, remote, selected, one_folder) = {
            let store = self.store.read(cx);
            let threads: Vec<Thread> = store.listed_threads().cloned().collect();
            (
                threads,
                store.workspace.projects.clone(),
                store.conn.clone(),
                store.remote().map(str::to_owned),
                store.selected.clone(),
                store.has_folder(),
            )
        };
        self.drawn_with(&threads, cx);
        let start = self.header_start(cx);
        let end = self.header_end(cx);
        let active: Vec<ThreadId> = self
            .store
            .read(cx)
            .active_threads()
            .into_iter()
            .map(|(active, _)| active.id)
            .collect();
        let rows = listed(&threads, &projects, &query);
        let searching = !query.trim().is_empty();
        // Searching, the threads found are one list; else the active ones come
        // first, the latest to become active first, then the closed ones.
        let (on_top, rest): (Vec<&Thread>, Vec<&Thread>) = match searching {
            true => (Vec::new(), rows),
            false => {
                let on_top = active.iter().filter_map(|id| rows.iter().find(|t| &t.id == id).copied()).collect();
                (on_top, rows.into_iter().filter(|t| !active.contains(&t.id)).collect())
            }
        };
        let listing = Listing {
            on_top,
            rest,
            projects: &projects,
            one_folder,
            selected,
            active,
            searching,
        };
        let list = match p.phone {
            true => self.phone_list(&listing, p, cx),
            false => self.desktop_list(&listing, p, cx),
        };
        let search = Input::new(&self.search)
            .appearance(false)
            .flex_1()
            .px_3()
            .cleanable(true)
            .prefix(
                Icon::new(IconName::Search)
                    .xsmall()
                    .text_color(p.muted_foreground),
            );
        let header = match self.list_title.clone() {
            Some(title) => titled_header(title, start, end, search, p),
            None => h_flex()
                .flex_none()
                .h(p.header_height)
                .when(end.is_some(), |d| d.pr_1())
                .border_b_1()
                .border_color(p.border)
                .children(start)
                .child(search)
                .children(end)
                .into_any_element(),
        };
        v_flex()
            .flex_1()
            .min_h_0()
            .bg(p.page)
            .child(header)
            .child(
                div()
                    .id("threads-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    // A horizontal swipe (including drawer momentum) must not scroll the phone list.
                    .when(p.phone, |list| list.restrict_scroll_to_axis())
                    .child(list),
            )
            .children(connection_trouble(&conn, remote.as_deref(), p))
            .into_any_element()
    }

    /// The list as a desktop shows it: the button for a new thread, then the
    /// threads, under a heading for the active ones and one for the closed
    /// ones when any is active.
    fn desktop_list(&self, listing: &Listing, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let mut list = v_flex().gap_px().px_2().py_2();
        if !listing.searching {
            list = list.child(self.new_thread_row(p, cx));
        }
        let sections = !listing.on_top.is_empty();
        if sections {
            list = list.child(section_label("Active", p));
        }
        for thread in listing.on_top.iter().chain(&listing.rest) {
            if sections && listing.rest.first() == Some(thread) {
                list = list.child(section_label("Closed", p));
            }
            list = list.child(self.thread_row(thread, listing.project(thread), listing.is_selected(thread), listing.is_active(thread), p, cx));
        }
        if listing.none_match() {
            list = list.child(no_match(p));
        }
        list.into_any_element()
    }

    /// The row at the top of the list that starts a new thread: shaped as a thread's
    /// row, filled with the accent so it stands out as the list's action.
    fn new_thread_row(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let fill = p.accent.opacity(crate::theme::GHOST_HOVER_OPACITY);
        h_flex()
            .id("new-thread")
            .mb_1()
            .gap_3()
            .items_center()
            .px_3()
            .py_2()
            .rounded(px(8.))
            .bg(p.accent_soft)
            .cursor_pointer()
            .text_sm()
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.foreground)
            .hover(move |d| d.bg(fill))
            .child(div().flex_none().text_color(p.accent).child(Icon::new(IconName::Plus).small()))
            .child("New thread")
            .claims_press()
            .on_click(cx.listener(|this, _, _, cx| this.start_new(cx)))
            .into_any_element()
    }
}

/// The heading of a part of the list: its active threads, or its closed ones.
fn section_label(label: &'static str, p: &Palette) -> AnyElement {
    div()
        .px_3()
        .pt_2()
        .pb_1()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.faint_foreground)
        .child(label)
        .into_any_element()
}

/// What the list says when a search finds no thread.
fn no_match(p: &Palette) -> AnyElement {
    div()
        .px_3()
        .py_4()
        .text_sm()
        .text_color(p.muted_foreground)
        .child("No thread matches.")
        .into_any_element()
}

/// The top of a list given a title: `start`, the title (after its icon) and
/// `end` in the top row, as a thread's header has them; `search` in a rounded field under it.
fn titled_header(
    title: ListTitle,
    start: Option<AnyElement>,
    end: Option<AnyElement>,
    search: Input,
    p: &Palette,
) -> AnyElement {
    let top = h_flex()
        .flex_none()
        .h(p.header_height)
        .pl(px(5.))
        .map(|d| if end.is_some() { d.pr_1() } else { d.pr_3() })
        .gap_3()
        .items_center()
        .children(start)
        .children(title.icon.map(|icon| Icon::new(icon).size(LIST_TITLE_SIZE).flex_none()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(LIST_TITLE_SIZE)
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.text),
        )
        .children(end);
    let field = h_flex()
        .h(p.touch)
        .items_center()
        .rounded_full()
        .bg(p.background)
        .child(search);
    v_flex()
        .flex_none()
        .border_b_1()
        .border_color(p.border)
        .child(top)
        .child(div().px(p.gutter).pb_3().child(field))
        .into_any_element()
}
