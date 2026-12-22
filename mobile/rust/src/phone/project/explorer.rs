//! Browse a project's folders or search the workspace without losing the
//! current folder. Back clears search, then goes up one folder at a time.

mod search;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::InputState;
use gpui_kit::component::v_flex;
use gpui_kit::{AnyElement, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, Task, TestSupportExt as _, Window};

use self::search::Search;
use crate::machine::Machine;
use crate::phone::colors::Palette;
use crate::phone::{Ask, ui};
use crate::tools::{self, Target, TreeRow};

/// The project's files.
pub(super) struct ExplorerView {
    machine: Entity<Machine>,
    target: Target,
    query: Entity<InputState>,
    /// The trimmed input the current search belongs to.
    term: String,
    search: Search,
    _query_events: Subscription,
    /// The rows opened, from the project's top down, each with the rows below it:
    /// the last one shows.
    trail: Vec<TreeRow>,
    /// Why the last row asked for couldn't be listed.
    error: Option<String>,
    /// The listing on its way; a new one replaces it.
    listing: Option<Task<()>>,
}

impl EventEmitter<Ask> for ExplorerView {}

impl ExplorerView {
    pub(super) fn new(machine: Entity<Machine>, target: Target, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (query, events) = Self::search_input(window, cx);
        Self { machine, target, query, term: String::new(), search: Search::Idle, _query_events: events, trail: Vec::new(), error: None, listing: None }
    }

    /// Re-read just the visible level from the host when returning to Explorer.
    pub(super) fn load(&mut self, cx: &mut Context<Self>) {
        if self.listing.is_none() && matches!(self.search, Search::Idle) {
            self.refresh(cx);
        }
    }

    /// List the row `asked` (the project's top when `None`) and show it: above
    /// the rows opened, or in place of the one shown when `again`.
    fn list(&mut self, asked: Option<TreeRow>, again: bool, cx: &mut Context<Self>) {
        let target = self.target.clone();
        let listing = self.machine.read(cx).with_session(move |session| tools::list_files(session, target, asked));
        self.listing = Some(cx.spawn(async move |this, cx| {
            let listed = listing.await;
            let _ = this.update(cx, |this, cx| {
                this.listing = None;
                match listed {
                    Ok(row) => {
                        if again {
                            this.trail.pop();
                        }
                        this.trail.push(row);
                        this.error = None;
                    }
                    Err(err) => this.error = Some(format!("{err:#}")),
                }
                cx.notify();
            });
        }));
    }

    /// Open `row`: a file in the file viewer, else the rows below it.
    fn open(&mut self, row: &TreeRow, cx: &mut Context<Self>) {
        match row.path.clone().filter(|_| row.is_file()) {
            Some(path) => {
                let machine = self.machine.read(cx).id().to_owned();
                cx.emit(Ask::File { machine, target: Some(self.target.clone()), path });
            }
            None => self.list(Some(row.clone()), false, cx),
        }
    }

    /// Return to the folder behind the results, or go up a level.
    pub(super) fn go_up(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.query.read(cx).value().is_empty() {
            self.query.update(cx, |input, cx| input.set_value("", window, cx));
            window.blur(cx);
            self.term.clear();
            self.search = Search::Idle;
            cx.notify();
            return true;
        }
        self.listing = None;
        if self.trail.len() < 2 {
            return false;
        }
        self.trail.pop();
        self.error = None;
        cx.notify();
        true
    }

    /// List the row shown again, as it is now.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.search, Search::Idle) {
            self.search(cx);
            return;
        }
        match self.trail.last() {
            Some(shown) => self.list(Some(shown.clone()), true, cx),
            None => self.list(None, false, cx),
        }
    }

    /// The rows below the one shown, and what to say when there are none.
    fn rows(&self, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(shown) = self.trail.last() else {
            return vec![ui::note("Loading…", p.muted_foreground, p).into_any_element()];
        };
        let mut rows = Vec::new();
        for row in &shown.children {
            let icon = if row.is_file() {
                IconName::File
            } else {
                IconName::Folder
            };
            let detail = row.children_count.map(|count| count.to_string()).unwrap_or_default();
            let opened = row.clone();
            let id = SharedString::from(format!("explorer-{}", row.label));
            let click = cx.listener(move |this, _, _, cx| this.open(&opened, cx));
            let detail = (detail, p.muted_foreground);
            rows.push(match row.projects.first() {
                Some(project) => ui::row_with_icon(id, ui::tile(&project.kind), row.label.clone(), detail, p, click),
                None => ui::row(id, icon, row.label.clone(), detail, p, click),
            });
        }
        if rows.is_empty() {
            return vec![ui::note("Nothing here.", p.muted_foreground, p).into_any_element()];
        }
        vec![ui::group(rows, p).into_any_element()]
    }
}

impl Render for ExplorerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let title = match self.trail.len() {
            0 | 1 => format!("{} · Explorer", self.target.project.name),
            _ => self.trail.last().map(|row| row.label.clone()).unwrap_or_default(),
        };
        let (id, body) = match &self.search {
            Search::Idle => ("explorer", ui::page().children(self.rows(&p, cx)).children(self.error.clone().map(|error| ui::note(error, p.danger, &p).id("explorer-failed").test_support()))),
            Search::Waiting { .. } | Search::Searching { .. } => ("explorer-progress", ui::page().child(ui::note("Searching…", p.muted_foreground, &p))),
            Search::Found(found) => ("explorer-results", ui::page().children(self.groups(found, &p, cx))),
            Search::Failed(why) => ("explorer-error", ui::page().child(ui::note(why.clone(), p.danger, &p))),
        };
        let refresh = ui::header_button("refresh-explorer", IconName::RefreshCw, "Refresh", &p).on_click(cx.listener(|this, _, _, cx| this.refresh(cx)));
        let header = ui::header(Some(ui::back(cx)), title, Some(refresh.into_any_element()), &p);
        let folder = self.trail.last().map(|row| row.row.as_str()).unwrap_or_default();
        let guard = code_code_touch_kit::page_scroll_guard(SharedString::from(format!("{id}/{folder}")), window, cx);
        ui::screen(id, v_flex().child(guard).flex_none().child(header).child(self.search_bar(&p, cx)), body)
    }
}
