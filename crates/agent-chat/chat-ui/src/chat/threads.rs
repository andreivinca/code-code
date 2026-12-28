// Written for agent-chat, after the thread list of Agentloft's sidebar (crates/loft-ui/src/workspace.rs: `render_sidebar`, `thread_row`), Apache-2.0, at 3a35dcf: a search row like the panels' headers of the program it is in, a row that starts a new thread, then the threads of the window's folder with the newest first, each row with its agent, title, state, how many files it changed where it works and agent activity, and the connection at the foot only while it is not up.
//! The thread list, reached on a phone on opening a project or navigating back, and in a
//! desktop's Lead once its last active thread closes.
//! While it shows, the host counts again every [`CHANGES_POLL`] how many
//! files each thread changed in the folder it works in.

mod phone;

use super::{ChatTitle, ChatView};
pub(crate) use agent_chat_model::threads::row_title;
use agent_chat_model::threads::in_tree;
pub(crate) use agent_chat_model::threads::started_by;
pub use agent_chat_model::threads::{Family, families, in_family_order};
use crate::active::{ActiveDot, ActiveThread, DotState};
use crate::store::{AppStore, ConnState, request_in};
use crate::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, Div, Stateful, Task, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use loft_protocol::{Project, Request, Response, Thread, ThreadId};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

/// How often the list has the files its threads changed counted again, while it shows.
const CHANGES_POLL: Duration = Duration::from_secs(10);

/// How many closed threads, or found by a search, the list shows at first, and adds each
/// time its end comes near.
pub(super) const LIST_PAGE: usize = 30;

/// A count is meaningful only in the workspace that was queried.
struct WorkspaceCount {
    revision: u64,
    files: Option<u32>,
}

/// At most one poll is in flight. Leaving and reopening the list invalidates
/// its entries so a response from the previous visit cannot repopulate them.
#[derive(Default)]
pub(super) struct ListedChanges {
    entries: HashMap<ThreadId, WorkspaceCount>,
    counting: bool,
    /// The threads the list showed when it was last drawn, since the last count.
    drawn: Vec<ThreadId>,
}

impl ListedChanges {
    fn current(&self, thread: &Thread) -> Option<&WorkspaceCount> {
        self.entries.get(&thread.id).filter(|entry| entry.revision == thread.workspace_revision)
    }

    fn needs_refresh(&self, threads: &[&Thread]) -> bool {
        threads.iter().any(|thread| self.current(thread).is_none())
    }

    /// Retain the last known count while refreshing the same workspace.
    fn begin<'a>(&mut self, threads: impl Iterator<Item = &'a Thread>) -> Vec<ThreadId> {
        self.entries = threads.map(|thread| {
            let files = self.current(thread).and_then(|entry| entry.files);
            (thread.id.clone(), WorkspaceCount { revision: thread.workspace_revision, files })
        }).collect();
        self.drawn.clear();
        self.counting = !self.entries.is_empty();
        self.entries.keys().cloned().collect()
    }

    fn finish(&mut self, counts: Option<&BTreeMap<ThreadId, u32>>) {
        self.counting = false;
        if let Some(counts) = counts {
            for (id, entry) in &mut self.entries {
                entry.files = counts.get(id).copied();
            }
        }
    }
}

/// What the window shows: the list of threads, or the chat of one.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum Screen {
    Threads,
    Chat,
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

/// The rendered list borrows host records. Active threads keep their saved
/// order. History and search results are sorted by the most recent update.
struct Listing<'a> {
    on_top: Vec<&'a Thread>,
    rest: Vec<&'a Thread>,
    /// Where each active thread comes among them, and how it is kept.
    active: HashMap<&'a ThreadId, (usize, &'a ActiveThread)>,
    searching: bool,
    /// Whether more threads follow the ones of `rest`.
    has_more: bool,
}

impl<'a> Listing<'a> {
    /// The list of `threads` as `query` narrows it, `limit` at most besides the active ones.
    fn new(
        threads: Vec<&'a Thread>,
        projects: &[Project],
        active: &'a [ActiveThread],
        query: &str,
        limit: usize,
    ) -> Self {
        let query = query.trim().to_lowercase();
        let searching = !query.is_empty();
        let matching_projects: HashSet<_> = projects.iter()
            .filter(|project| searching && project.name.to_lowercase().contains(&query))
            .map(|project| &project.id)
            .collect();
        let active: HashMap<_, _> = active.iter().enumerate().map(|(index, entry)| (&entry.id, (index, entry))).collect();
        let (mut on_top, mut rest): (Vec<_>, Vec<_>) = threads.into_iter()
            .filter(|t| {
                !searching || matching_projects.contains(&t.project_id) || t.title.to_lowercase().contains(&query)
                    || (t.title == "New thread" && row_title(t).to_lowercase().contains(&query))
            })
            .partition(|t| !searching && active.contains_key(&t.id));
        on_top.sort_by_key(|t| active[&t.id].0);
        rest.sort_by_key(|t| std::cmp::Reverse(t.updated_at_ms));
        let has_more = rest.len() > limit;
        rest.truncate(limit);
        Self { on_top, rest, active, searching, has_more }
    }

    /// The threads it shows.
    fn shown(&self) -> Vec<&'a Thread> {
        self.on_top.iter().chain(&self.rest).copied().collect()
    }

    /// How the dot of `thread` stands; `None` when it is active no longer.
    fn dot(&self, thread: &Thread) -> Option<DotState> {
        let (_, entry) = self.active.get(&thread.id)?;
        Some(ActiveDot::of(entry, thread, None).state)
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

/// The threads of the chat of `store` that its list shows.
fn threads_in_list(store: &AppStore) -> Vec<&Thread> {
    let active: HashSet<_> = store.active.list().into_iter().map(|entry| entry.id).collect();
    store.listed_threads().filter(|thread| in_tree(thread, active.contains(&thread.id))).collect()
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
        self.cancel_draft_move();
        self.store.update(cx, |store, cx| store.select_thread(thread, cx));
        self.screen = Screen::Chat;
        cx.notify();
    }

    /// Reveal the conversation already presented by the IDE, without a second selection.
    pub fn reveal_presented(&mut self, thread: loft_protocol::ThreadId, cx: &mut Context<Self>) {
        self.cancel_draft_move();
        self.store.update(cx, |store, cx| store.reveal_presented(thread, cx));
        self.screen = Screen::Chat;
        cx.notify();
    }

    /// Start a new thread and show its chat; also for the program the chat is in.
    pub fn start_new(&mut self, cx: &mut Context<Self>) {
        self.draft_source = None;
        self.store.update(cx, |store, cx| store.new_thread(cx));
        self.screen = Screen::Chat;
        cx.notify();
    }

    /// Change project before sending the first message. A cancelled setup leaves the
    /// source intact, and a later + supersedes this request.
    pub fn start_new_from(&mut self, source: gpui_kit::WeakEntity<Self>, id: ThreadId, cx: &mut Context<Self>) {
        self.start_new(cx);
        self.draft_source = Some((source, id));
    }

    pub fn awaiting_draft(&self) -> bool {
        self.draft_source.is_some()
    }

    /// Leaving the destination while it connects must not move later edits.
    pub fn cancel_draft_move(&mut self) {
        self.draft_source = None;
    }

    pub(super) fn move_draft(&mut self, source: gpui_kit::WeakEntity<Self>, id: ThreadId, target: &ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(Some((text, cursor, images, pasted))) = source.update(cx, |old, cx| {
            let store = old.store.read(cx);
            if store.selected.as_ref() != Some(&id) || !store.listed_threads().any(|t| t.id == id && !t.is_started()) {
                return None;
            }
            let composer = old.composers.get(&id)?;
            let text = composer.read(cx).value().to_string();
            let cursor = composer.read(cx).cursor();
            old.draft_saves.remove(&id);
            composer.update(cx, |input, cx| input.set_value("", window, cx));
            old.store.update(cx, |store, cx| {
                store.set_draft(id.clone(), String::new(), cx);
                store.close_active(&id, cx);
                store.clear_selection(cx);
            });
            // Let the phone remember the cleared selection before it drops this screen.
            cx.notify();
            Some((text, cursor, old.attachments.remove(&id), old.pasted.remove(&id)))
        }) else {
            return;
        };
        if let Some(images) = images {
            self.attachments.insert(target.clone(), images);
        }
        if let Some(pasted) = pasted {
            self.pasted.insert(target.clone(), pasted);
        }
        if !text.is_empty() {
            let thread = self.store.update(cx, |store, cx| store.ensure_thread(target, cx));
            let composer = self.composer_for(&thread, window, cx);
            composer.update(cx, |input, cx| {
                input.set_value(text.clone(), window, cx);
                input.set_selected_range(cursor..cursor, cx);
            });
            self.store.update(cx, |store, cx| store.set_draft(target.clone(), text, cx));
        }
        cx.emit(super::DraftMoved);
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

    /// Whether the window shows the list of threads.
    pub fn lists_threads(&self) -> bool {
        self.screen == Screen::Threads
    }

    /// Whether the window shows the chat of a new thread with nothing in it: no message
    /// sent, and none being written.
    pub fn shows_unused(&self, cx: &gpui_kit::App) -> bool {
        let Some(shown) = self.shown_thread(cx) else {
            return false;
        };
        let written = self.composers.get(&shown).is_some_and(|composer| self.has_draft(&shown, composer, cx));
        let unused = |thread: &Thread| !thread.is_started() && thread.draft_text().is_none();
        !written && self.store.read(cx).listed_threads().any(|thread| thread.id == shown && unused(thread))
    }

    /// Show the list of threads, closing the thread left when nothing is in it. A chat
    /// whose switch is in the title bar has none: the program showing it shows another
    /// chat instead, or hides it.
    pub fn show_threads(&mut self, cx: &mut Context<Self>) {
        if self.switch_in_title_bar {
            cx.notify();
            return;
        }
        if self.shows_unused(cx) {
            self.store.update(cx, |store, cx| store.clear_selection(cx));
        }
        self.screen = Screen::Threads;
        self.listed_changes.entries.clear();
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

    /// Show the next page of the list.
    pub(super) fn list_more(&mut self, cx: &mut Context<Self>) {
        self.listed += LIST_PAGE;
        cx.notify();
    }

    /// The list was drawn with the threads `drawn`. Refresh counts when threads enter it or
    /// move between workspaces.
    fn drawn_with(&mut self, drawn: Vec<ThreadId>, changed: bool, cx: &mut Context<Self>) {
        self.listed_changes.drawn = drawn;
        if !self.listed_changes.counting && changed {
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
        let shown = self.screen == Screen::Threads && !self.listed_changes.drawn.is_empty();
        if !shown || store.conn != ConnState::Connected || self.listed_changes.counting {
            return;
        }
        let drawn: HashSet<_> = self.listed_changes.drawn.drain(..).collect();
        let thread_ids = self.listed_changes.begin(store.listed_threads().filter(|thread| drawn.contains(&thread.id)));
        if thread_ids.is_empty() {
            return;
        }
        let request = Request::CountThreadChanges { thread_ids };
        request_in(&self.store, request, cx, move |view: &mut Self, result, cx| {
            let counts = match &result {
                Ok(Response::ThreadChanges { changed_files, .. }) => Some(changed_files),
                _ => None,
            };
            view.listed_changes.finish(counts);
            cx.notify();
        });
    }

    /// How many files `thread` changed where it works, for its row, as the host last
    /// counted them: their count after the changes' icon, which says it when hovered;
    /// `None` when it changed none, or they were not counted.
    pub(super) fn changes_mark(&self, thread: &Thread, p: &Palette) -> Option<Stateful<Div>> {
        let count = self.listed_changes.current(thread)?.files.filter(|count| *count > 0)?;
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

    /// The list of threads, with its search, a button for a new thread and
    /// the connection at the foot.
    pub(super) fn render_threads(
        &mut self,
        p: &Palette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let search = self.search.clone();
        let query = search.read(cx).value().to_string();
        let store = self.store.read(cx);
        let threads = threads_in_list(store);
        let active = store.active.list();
        let listing = Listing::new(threads, &store.workspace.projects, &active, &query, self.listed);
        let shown = listing.shown();
        let changed = self.listed_changes.needs_refresh(&shown);
        let drawn = shown.iter().map(|thread| thread.id.clone()).collect();
        let list = self.phone_list(&listing, p, cx);
        let connection = connection_trouble(&store.conn, store.remote(), p);
        self.drawn_with(drawn, changed, cx);
        let start = self.header_start(p, cx);
        let search = Input::new(&search)
            .appearance(false)
            .flex_1()
            .px_3()
            .cleanable(true)
            .prefix(
                Icon::new(IconName::Search)
                    .xsmall()
                    .text_color(p.muted_foreground),
            );
        let header = match self.title.clone() {
            Some(title) => titled_header(title, start, search, p),
            None => h_flex()
                .flex_none()
                .h(p.header_height)
                .border_b_1()
                .border_color(p.border)
                .children(start)
                .child(search)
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
                    .track_scroll(&self.thread_list_scroll)
                    // A horizontal swipe (including drawer momentum) must not scroll the phone list.
                    .when(p.phone, |list| list.restrict_scroll_to_axis())
                    .child(list),
            )
            .children(connection)
            .into_any_element()
    }

}

fn no_match(p: &Palette) -> AnyElement {
    div()
        .px_3()
        .py_4()
        .text_sm()
        .text_color(p.muted_foreground)
        .child("No thread matches.")
        .into_any_element()
}

fn titled_header(
    title: ChatTitle,
    start: Option<AnyElement>,
    search: Input,
    p: &Palette,
) -> AnyElement {
    let top = h_flex()
        .flex_none()
        .h(p.header_height)
        .pl(px(5.))
        .pr_3()
        .gap_3()
        .items_center()
        .children(start)
        .child(title.render(p));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn thread(id: &str, updated: i64) -> Thread {
        serde_json::from_value(serde_json::json!({
            "id": id, "project_id": "p", "title": id, "harness": "claude", "cwd": "/src",
            "model": null, "permission_mode": null, "native_session_id": "started",
            "status": "idle", "created_at_ms": 0, "updated_at_ms": updated,
        })).unwrap()
    }

    #[test]
    fn history_preserves_active_order_and_search_includes_draft_titles() {
        let older = thread("older", 1);
        let newer = thread("newer", 2);
        let mut draft = thread("New thread", 3);
        draft.native_session_id = None;
        draft.draft = Some("  Older plan\nDetails".into());
        assert!(in_tree(&draft, false));
        let active = [&older, &newer].map(|thread| ActiveThread { id: thread.id.clone(), unread: false, touched_at_ms: 0 });
        let list = |query| Listing::new(vec![&newer, &draft, &older], &[], &active, query, LIST_PAGE);
        let all = list("");
        assert_eq!(all.on_top.iter().map(|t| row_title(t)).collect::<Vec<_>>(), ["older", "newer"]);
        assert_eq!(row_title(all.rest[0]), "Older plan");
        let filtered = list(" OLDER ");
        assert!(filtered.on_top.is_empty());
        assert_eq!(filtered.rest.iter().map(|t| row_title(t)).collect::<Vec<_>>(), ["Older plan", "older"]);
        assert!(filtered.dot(&older).is_some() && filtered.dot(&draft).is_none());
        assert!(list("unrelated").none_match());
    }

    #[test]
    fn a_page_holds_the_newest_closed_threads_and_every_active_one() {
        let threads: Vec<_> = (0..5).map(|n| thread(&n.to_string(), n)).collect();
        let active = [ActiveThread { id: threads[0].id.clone(), unread: false, touched_at_ms: 0 }];
        let shown = |limit| {
            let list = Listing::new(threads.iter().collect(), &[], &active, "", limit);
            (list.shown().iter().map(|thread| thread.id.0.as_str()).collect::<Vec<_>>(), list.has_more)
        };
        assert_eq!(shown(2), (vec!["0", "4", "3"], true));
        assert_eq!(shown(4), (vec!["0", "4", "3", "2", "1"], false));
    }

    #[test]
    fn counts_survive_a_failed_refresh_but_never_a_workspace_move() {
        let mut thread = thread("working", 1);
        let counts = BTreeMap::from([(thread.id.clone(), 4)]);
        let mut changes = ListedChanges::default();
        changes.begin(std::iter::once(&thread));
        changes.finish(Some(&counts));
        assert!(!changes.needs_refresh(&[&thread]));
        changes.begin(std::iter::once(&thread));
        changes.finish(None);
        assert_eq!(changes.current(&thread).unwrap().files, Some(4));
        changes.begin(std::iter::once(&thread));
        thread.workspace_revision += 1;
        changes.finish(Some(&counts));
        assert!(changes.needs_refresh(&[&thread]));
        assert!(changes.current(&thread).is_none());
        changes.begin(std::iter::once(&thread));
        assert_eq!(changes.current(&thread).unwrap().files, None);
        changes.entries.clear();
        changes.finish(Some(&counts));
        assert!(changes.current(&thread).is_none());
        assert!(changes.begin(std::iter::empty()).is_empty());
        assert!(!changes.counting);
    }
}
