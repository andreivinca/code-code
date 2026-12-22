//! The Results page: what the queries that ran returned, a grid each and their messages,
//! and the rows opened from the tree. Rows are read as the user scrolls to them, and are
//! changed on the computer.

use code_code_touch_kit::{SheetHeader, open_menu, page_scroll_guard};
use gpui_kit::assets::IconName;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Task,
    TestSupportExt as _, Window, div,
};

use super::DataAsk;
use super::grid::Grid;
use crate::machine::Machine;
use crate::phone::colors::Palette;
use crate::phone::{Ask, ui};
use crate::tools::Target;
use crate::tools::data::{self, View, ViewSummary, Views};

/// The grids and texts open there, one shown.
pub(in crate::phone::project) struct ResultsView {
    machine: Entity<Machine>,
    target: Target,
    /// What is open there; `None` before the first listing.
    listed: Option<Views>,
    /// The title of the document to show, once listed.
    asked: Option<String>,
    /// The view shown, by its name.
    view: Option<String>,
    /// What it shows; `None` until read.
    content: Option<Content>,
    /// The row of its grid shown whole.
    row: Option<usize>,
    error: Option<String>,
    /// The listing on its way; a new one replaces it.
    listing: Option<Task<()>>,
    /// The view, or more of its rows, on its way.
    reading: Option<Task<()>>,
}

/// What a view shows.
struct Content {
    body: Body,
    /// What the project says of it (`42 rows`).
    status: String,
    /// Why what it shows failed.
    error: Option<String>,
    /// Whether its rows can be changed, on the computer, whose status then says how.
    editable: bool,
}

enum Body {
    Text(String),
    Grid(Grid),
}

impl Content {
    fn new(mut view: View) -> Self {
        let (status, error, editable) = (std::mem::take(&mut view.status), view.error.take(), view.editable);
        let body = match view.text.take() {
            Some(text) => Body::Text(text),
            None => Body::Grid(Grid::new(view)),
        };
        Self { body, status, error, editable }
    }
}

impl EventEmitter<Ask> for ResultsView {}
impl EventEmitter<DataAsk> for ResultsView {}

impl ResultsView {
    pub(super) fn new(machine: Entity<Machine>, target: Target) -> Self {
        Self { machine, target, listed: None, asked: None, view: None, content: None, row: None, error: None, listing: None, reading: None }
    }

    /// Show what the document titled `document` shows when the page is next listed, as it is then.
    pub(super) fn turn_to(&mut self, document: String) {
        self.asked = Some(document);
        self.view = None;
        self.content = None;
        self.row = None;
    }

    /// List what is open there, and show it.
    pub(in crate::phone::project) fn load(&mut self, cx: &mut Context<Self>) {
        let target = self.target.clone();
        let listing = self.machine.read(cx).with_session(move |session| data::views(session, target));
        self.listing = Some(cx.spawn(async move |this, cx| {
            let listed = listing.await;
            let _ = this.update(cx, |this, cx| {
                this.listing = None;
                match listed {
                    Ok(listed) => this.follow(listed, cx),
                    Err(err) => this.error = Some(format!("{err:#}")),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Show what `listed` leads to: the view shown while it is open there, unless its
    /// code-code went on to another document since.
    fn follow(&mut self, listed: Views, cx: &mut Context<Self>) {
        let document = document_to_show(&listed, self.asked.take(), self.listed.as_ref(), self.view.as_deref());
        let views: Vec<&ViewSummary> = listed.views.iter().filter(|view| Some(&view.document) == document.as_ref()).collect();
        let kept = views.iter().any(|view| Some(&view.view) == self.view.as_ref());
        let first = views.iter().find(|view| view.error.is_some()).or(views.first()).map(|view| view.view.clone());
        self.listed = Some(listed);
        self.error = None;
        match first {
            Some(_) if kept && self.content.is_some() => {}
            Some(_) if kept => self.read(cx),
            Some(first) => self.open(first, cx),
            None => self.turn_to_nothing(),
        }
    }

    fn turn_to_nothing(&mut self) {
        self.view = None;
        self.content = None;
        self.row = None;
        self.reading = None;
    }

    /// Show the view named `name`, read now.
    fn open(&mut self, name: String, cx: &mut Context<Self>) {
        self.turn_to_nothing();
        self.view = Some(name);
        self.read(cx);
    }

    /// Read the view shown from its first row.
    fn read(&mut self, cx: &mut Context<Self>) {
        self.read_from(0, |this, view| this.content = Some(Content::new(view)), cx);
    }

    /// Read the rows after those read so far, unless they are on their way or couldn't be read.
    pub(super) fn read_on(&mut self, cx: &mut Context<Self>) {
        let Some(read) = self.grid().map(Grid::read).filter(|_| self.reading.is_none() && self.error.is_none()) else {
            return;
        };
        let extend = |this: &mut Self, view| {
            if let Some(Content { body: Body::Grid(grid), .. }) = &mut this.content {
                grid.extend(view);
            }
        };
        self.read_from(read, extend, cx);
    }

    /// Read the view shown from row `offset`, then `done` with it.
    fn read_from(&mut self, offset: usize, done: impl FnOnce(&mut Self, View) + 'static, cx: &mut Context<Self>) {
        let Some(name) = self.view.clone() else {
            return;
        };
        let target = self.target.clone();
        let reading = self.machine.read(cx).with_session(move |session| data::view(session, target, name, offset));
        self.reading = Some(cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                match read {
                    Ok(view) => done(this, view),
                    Err(err) => this.error = Some(format!("{err:#}")),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// List what is open there again, and read the view shown again.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.content = None;
        self.row = None;
        self.load(cx);
    }

    /// The grid shown, if it is one.
    pub(super) fn grid(&self) -> Option<&Grid> {
        match &self.content {
            Some(Content { body: Body::Grid(grid), .. }) => Some(grid),
            _ => None,
        }
    }

    /// Show row `index` of the grid whole.
    pub(super) fn show_row(&mut self, index: usize, cx: &mut Context<Self>) {
        self.row = Some(index);
        cx.notify();
    }

    /// Go back from the row shown whole to its grid: whether one was.
    pub(in crate::phone::project) fn close_row(&mut self, cx: &mut Context<Self>) -> bool {
        cx.notify();
        self.row.take().is_some()
    }

    /// The view shown, as listed.
    fn shown(&self) -> Option<&ViewSummary> {
        let name = self.view.as_ref()?;
        self.listed.as_ref()?.views.iter().find(|view| view.view == *name)
    }

    /// The menu of the documents that show something there.
    fn documents_menu(&self, cx: &mut Context<Self>) -> impl Fn(&mut Window, &mut App) + 'static {
        let view = cx.entity().downgrade();
        let shown = self.shown().map(|view| view.document.clone());
        let mut documents: Vec<String> = self.listed.iter().flat_map(|listed| &listed.views).map(|view| view.document.clone()).collect();
        documents.dedup();
        move |window, cx| {
            let entry = |document: &String| {
                let (view, picked) = (view.clone(), document.clone());
                let icon = match shown.as_ref() == Some(document) {
                    true => IconName::Check,
                    false => IconName::Table,
                };
                PopupMenuItem::new(document.clone()).icon(icon).on_click(move |_, _, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.turn_to(picked.clone());
                        this.load(cx);
                    });
                })
            };
            open_menu(SheetHeader::new("Open results", IconName::Table), documents.iter().map(entry).collect(), |_| {}, window, cx);
        }
    }

    /// The results of the run shown, one picked by its name.
    fn tabs(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shown = self.shown()?;
        let views: Vec<&ViewSummary> = self.listed.iter().flat_map(|listed| &listed.views).filter(|view| view.document == shown.document).collect();
        if views.len() < 2 {
            return None;
        }
        let count = views.len();
        let pills = views.into_iter().enumerate().map(|(index, view)| {
            let (name, color) = (view.view.clone(), match view.error {
                Some(_) => p.danger,
                None => p.foreground,
            });
            let pill = ui::Pill { id: SharedString::from(format!("result-{index}")).into(), label: view.title.clone().into(), color, place: (index + 1, count), selected: view.view == shown.view };
            ui::pill(pill, p, cx.listener(move |this, _, _, cx| this.open(name.clone(), cx)))
        });
        Some(ui::pills("results", "Results", pills, p).into_any_element())
    }

    /// The view shown: its tabs, what is said of it, and its rows or text.
    fn content(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let error = self.error.clone().map(|error| ui::note(error, p.danger, p).id("results-error").test_support());
        let page = v_flex().flex_1().min_h_0().children(self.tabs(p, cx)).children(error);
        let Some(content) = &self.content else {
            let waiting = self.listing.is_some() || self.reading.is_some();
            let note = match (waiting, &self.error) {
                (true, _) => Some("Loading…"),
                (false, None) => Some("No results yet: run a query, or open a table's rows from the tree."),
                (false, Some(_)) => None,
            };
            return page.children(note.map(|note| ui::note(note, p.muted_foreground, p))).into_any_element();
        };
        let failed = content.error.clone().map(|error| ui::note(error, p.danger, p).id("result-failed").test_support());
        let said = match content.editable {
            true => "Read-only here: edit it on the computer.".to_owned(),
            false => content.status.clone(),
        };
        let said = (!said.is_empty()).then(|| ui::note(said, p.muted_foreground, p));
        let body = match &content.body {
            Body::Grid(grid) => grid.render(p, cx),
            Body::Text(text) => div().id("result-text").flex_1().min_h_0().overflow_y_scroll().child(ui::page().child(ui::code(text.clone(), p))).test_support().into_any_element(),
        };
        page.children(failed).children(said).child(body).into_any_element()
    }
}

/// The document of `listed` to show: the one `asked` for; else the one its code-code
/// shows, when it went on to it since the listing `before`; else the one of the view shown,
/// named `view`; else the last one its code-code opened. Only one that shows something.
fn document_to_show(listed: &Views, asked: Option<String>, before: Option<&Views>, view: Option<&str>) -> Option<String> {
    let active = listed.active_document.clone();
    let went_on = active.clone().filter(|_| before.is_none_or(|before| before.active_document != active));
    let current = listed.views.iter().find(|open| Some(open.view.as_str()) == view).map(|open| open.document.clone());
    let last = listed.views.last().map(|view| view.document.clone());
    [asked, went_on, current, active, last].into_iter().flatten().find(|document| listed.views.iter().any(|view| view.document == *document))
}

impl Render for ResultsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let guard = page_scroll_guard(SharedString::from(format!("results/{}/{:?}", self.view.as_deref().unwrap_or_default(), self.row)), window, cx);
        let screen = v_flex().size_full().child(guard);
        if let Some((index, record)) = self.row.and_then(|index| Some((index, self.grid()?.record(index, &p)?))) {
            let header = ui::header(Some(ui::back(cx)), format!("Row {}", index + 1), None, &p);
            return screen.child(ui::screen("record", header, ui::page().child(record)));
        }
        let title = self.shown().map_or_else(|| format!("{} · Results", self.target.project.name), |view| view.document.clone());
        let documents = self.shown().map(|_| {
            let menu = self.documents_menu(cx);
            ui::header_button("open-results", IconName::Ellipsis, "Open results", &p).on_click(move |_, window, cx| menu(window, cx))
        });
        let refresh = ui::header_button("refresh-results", IconName::RefreshCw, "Refresh", &p).on_click(cx.listener(|this, _, _, cx| this.refresh(cx)));
        let end = h_flex().flex_none().gap_2().children(documents).child(refresh);
        screen.child(ui::header(Some(ui::back(cx)), title, Some(end.into_any_element()), &p)).child(self.content(&p, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The views named `views`, each `document/name`, open where `active` shows.
    fn open(views: &[&str], active: &str) -> Views {
        let summary = |view: &&str| {
            let (document, title) = view.split_once('/').unwrap();
            ViewSummary { view: (*view).to_owned(), title: title.to_owned(), document: document.to_owned(), error: None }
        };
        Views { views: views.iter().map(summary).collect(), active_document: Some(active.to_owned()) }
    }

    #[test]
    fn the_page_stays_on_a_run_until_another_document_shows_there_or_is_asked_for() {
        let before = open(&["Q1/Results", "Q2/Results"], "Q2");
        let show = |listed: &Views, asked: Option<&str>, view| document_to_show(listed, asked.map(str::to_owned), Some(&before), view);
        assert_eq!(document_to_show(&before, None, None, None).as_deref(), Some("Q2"));
        assert_eq!(show(&before, None, Some("Q1/Results")).as_deref(), Some("Q1"), "the user picked it on the phone");
        let agent = open(&["Q1/Results", "Q2/Results", "Q3/Results"], "Q3");
        assert_eq!(show(&agent, None, Some("Q1/Results")).as_deref(), Some("Q3"), "an agent ran another query");
        assert_eq!(show(&agent, Some("Q2"), Some("Q1/Results")).as_deref(), Some("Q2"));
        let not_run = open(&["Q1/Results"], "Q4");
        assert_eq!(show(&not_run, None, None).as_deref(), Some("Q1"), "a query that never ran shows nothing");
        assert_eq!(show(&open(&[], "Q4"), Some("Q4"), None), None);
    }
}
