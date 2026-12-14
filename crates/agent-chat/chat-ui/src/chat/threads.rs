// Written for agent-chat, after the thread list of Agentloft's sidebar (crates/loft-ui/src/workspace.rs: `render_sidebar`, `thread_row`), Apache-2.0, at 3a35dcf: a search row like the panels' headers of the program it is in, a dashed row that starts a new thread, then the threads of the window's folder with the newest first, each row with its agent, title, state and (for a window with no folder) project, and the connection at the foot only while it is not up.
//! The window's list of threads. It is shown when the window opens and
//! from the chat's Threads button; a new thread or a row opens the chat.

use super::ChatView;
use super::terminal::TerminalThread;
use crate::brand::agent_logo;
use crate::press::ClaimsPress as _;
use crate::spinner::Spinner;
use crate::store::ConnState;
use crate::theme::{Palette, relative_time};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use loft_protocol::{Project, Thread, ThreadStatus};

/// What the window shows: the list of threads, the chat of one, or the shell of
/// a terminal thread (by its id).
#[derive(Clone, PartialEq, Eq)]
pub(super) enum Screen {
    Threads,
    Chat,
    Terminal(String),
}

/// A row of the list: an agent's thread, or a terminal thread.
enum Row<'a> {
    Agent(&'a Thread),
    Terminal(TerminalThread),
}

impl Row<'_> {
    /// When it last changed, as the list orders rows: newest first.
    fn changed_at_ms(&self) -> i64 {
        match self {
            Row::Agent(thread) => thread.updated_at_ms,
            Row::Terminal(thread) => thread.created_at_ms,
        }
    }
}

/// The rows to list, newest first: the agents' threads `listed` gives, and the
/// terminal threads whose title holds the search.
fn rows<'a>(agents: Vec<&'a Thread>, terminals: Vec<TerminalThread>, query: &str) -> Vec<Row<'a>> {
    let query = query.trim().to_lowercase();
    let terminals = terminals
        .into_iter()
        .filter(|t| query.is_empty() || t.title.to_lowercase().contains(&query))
        .map(Row::Terminal);
    let mut rows: Vec<Row<'a>> = agents.into_iter().map(Row::Agent).chain(terminals).collect();
    rows.sort_by_key(|row| std::cmp::Reverse(row.changed_at_ms()));
    rows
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

/// The height of the search row, as the panels of the program the chat is in
/// have their headers.
const SEARCH_ROW_HEIGHT: gpui_kit::Pixels = px(36.);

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

    /// Start a new thread and show its chat.
    fn start_new(&mut self, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| store.new_thread(cx));
        self.screen = Screen::Chat;
        cx.notify();
    }

    /// The thread whose chat the window shows; `None` while it shows the list
    /// of threads, or a new thread not started yet.
    pub fn shown_thread(&self, cx: &gpui_kit::App) -> Option<loft_protocol::ThreadId> {
        match self.screen {
            Screen::Threads | Screen::Terminal(_) => None,
            Screen::Chat => self.store.read(cx).selected.clone(),
        }
    }

    /// Back to the list, from the chat's Threads button.
    pub(super) fn show_threads(&mut self, cx: &mut Context<Self>) {
        self.screen = Screen::Threads;
        cx.notify();
    }

    fn thread_row(
        &self,
        thread: &Thread,
        project: Option<&Project>,
        selected: bool,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = thread.id.clone();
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
        // An unsent draft names a new thread until it has a real title.
        let title = match thread.draft_text() {
            Some(draft) if !thread.is_started() && thread.title == "New thread" => {
                draft.lines().next().unwrap_or(draft).trim().to_owned()
            }
            _ => thread.title.clone(),
        };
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
            .child(div().flex_none().child(trailing))
            .claims_press()
            .on_click(cx.listener(move |this, _, _, cx| this.open_listed(id.clone(), cx)))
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
            // The window's folder's only.
            let threads: Vec<Thread> = store
                .workspace
                .threads
                .iter()
                .filter(|t| store.lists(t))
                .cloned()
                .collect();
            (
                threads,
                store.workspace.projects.clone(),
                store.conn.clone(),
                store.remote().map(str::to_owned),
                store.selected.clone(),
                store.has_folder(),
            )
        };
        let end = self.header_end(cx);
        let rows = rows(
            listed(&threads, &projects, &query),
            self.terminal_thread_list(cx),
            &query,
        );
        let searching = !query.trim().is_empty();
        let mut list = v_flex().gap_px().px_2().py_2();
        if !searching {
            list = list.child(self.new_thread_row(p, cx));
        }
        let none_match = searching && rows.is_empty();
        for row in rows {
            let thread = match row {
                Row::Agent(thread) => thread,
                Row::Terminal(thread) => {
                    list = list.child(self.terminal_row(&thread, p, cx));
                    continue;
                }
            };
            // In one folder every row's project is the same: not named.
            let project = projects
                .iter()
                .find(|pr| pr.id == thread.project_id)
                .filter(|_| !one_folder);
            let is_selected = selected.as_ref() == Some(&thread.id);
            list = list.child(self.thread_row(thread, project, is_selected, p, cx));
        }
        if none_match {
            list = list.child(
                div()
                    .px_3()
                    .py_4()
                    .text_sm()
                    .text_color(p.muted_foreground)
                    .child("No thread matches."),
            );
        }
        v_flex()
            .flex_1()
            .min_h_0()
            .bg(p.background)
            .child(
                h_flex()
                    .flex_none()
                    .h(SEARCH_ROW_HEIGHT)
                    .when(end.is_some(), |d| d.pr_1())
                    .border_b_1()
                    .border_color(p.border)
                    .child(
                        Input::new(&self.search)
                            .appearance(false)
                            .flex_1()
                            .px_3()
                            .cleanable(true)
                            .prefix(
                                Icon::new(IconName::Search)
                                    .xsmall()
                                    .text_color(p.muted_foreground),
                            ),
                    )
                    .children(end),
            )
            .child(
                div()
                    .id("threads-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(list),
            )
            .children(connection_trouble(&conn, remote.as_deref(), p))
            .into_any_element()
    }

    /// A terminal thread's row: a terminal for the agent's logo, its title and
    /// when it was made. A closed one is dimmed, says so, and does not open.
    fn terminal_row(&self, thread: &TerminalThread, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let id = thread.id.clone();
        let when = match thread.closed {
            true => format!("Closed · {}", relative_time(thread.created_at_ms)),
            false => relative_time(thread.created_at_ms),
        };
        h_flex()
            .id(SharedString::from(format!("terminal-thread-{}", thread.id)))
            .gap_3()
            .items_center()
            .px_3()
            .py_2()
            .rounded(px(8.))
            .when(thread.closed, |row| row.opacity(0.5))
            .when(!thread.closed, |row| {
                row.cursor_pointer()
                    .hover(|d| d.bg(p.hover))
                    .claims_press()
                    .on_click(cx.listener(move |this, _, _, cx| this.open_terminal_thread(&id, cx)))
            })
            .child(
                div()
                    .flex_none()
                    .text_color(p.muted_foreground)
                    .child(Icon::new(IconName::SquareTerminal).small()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(thread.title.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(p.faint_foreground)
                    .child(when),
            )
            .into_any_element()
    }

    /// The row at the top of the list that starts a new thread: dashed, so it
    /// isn't taken for one of the threads.
    /// Beside it, when the chat has terminal threads, a square button starts one
    /// (to run an agent's own CLI, e.g. `claude --remote-control`).
    fn new_thread_row(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let has_terminals = self.terminal_threads.is_some();
        h_flex()
            .mb_1()
            .gap_1()
            .child(
                dashed_button("new-thread", p)
                    .flex_1()
                    .gap_3()
                    .px_3()
                    .child(div().flex_none().child(Icon::new(IconName::SquarePen).small()))
                    .child("New thread")
                    .on_click(cx.listener(|this, _, _, cx| this.start_new(cx))),
            )
            .when(has_terminals, |row| {
                row.child(
                    dashed_button("new-terminal-thread", p)
                        .flex_none()
                        .w(NEW_THREAD_ROW_HEIGHT)
                        .justify_center()
                        .tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new("New terminal thread")
                                .build(window, cx)
                        })
                        .child(Icon::new(IconName::SquareTerminal).small())
                        .on_click(cx.listener(|this, _, _, cx| this.start_terminal(cx))),
                )
            })
            .into_any_element()
    }
}

/// The height of the row that starts a new thread, and the width of the
/// square terminal button beside it.
const NEW_THREAD_ROW_HEIGHT: gpui_kit::Pixels = px(36.);

/// A dashed button of the row that starts a new thread.
fn dashed_button(id: &'static str, p: &Palette) -> gpui_kit::Stateful<gpui_kit::Div> {
    h_flex()
        .id(id)
        .h(NEW_THREAD_ROW_HEIGHT)
        .items_center()
        .rounded(px(8.))
        .border_1()
        .border_dashed()
        .border_color(p.border)
        .cursor_pointer()
        .text_sm()
        .text_color(p.muted_foreground)
        .hover(|d| d.bg(p.hover).text_color(p.foreground))
        .claims_press()
}
