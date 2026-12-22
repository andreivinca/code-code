//! The Query page: the documents open there, one shown, as in the editor area of the
//! computer: a query over its results, or a view of its own (a table's rows to edit, its
//! design). Each stays as it was left while it is open there.

use std::collections::HashMap;

use anyhow::Result;
use code_code_remote_client::Session;
use code_code_touch_kit::{SheetHeader, Split, TOUCH_TARGET, open_menu, page_scroll_guard, pressable};
use code_code_view_ui::colors;
use gpui_kit::assets::IconName;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{Icon, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, TestSupportExt as _, Window, div, rgb,
};

use super::pane::{OpenStatements, ViewPane};
use super::query::{CloseResults, QueryDocument};
use crate::machine::Machine;
use crate::phone::colors::Palette;
use crate::phone::{Ask, ui};
use crate::tools::Target;
use crate::tools::data::{self, Contexts, Document, DocumentKind};

/// The documents open there, one shown.
pub(in crate::phone::project) struct DocumentsView {
    machine: Entity<Machine>,
    target: Target,
    /// The documents open there; `None` before the first listing.
    listed: Option<Vec<Document>>,
    /// The connection they were last listed through, which what changes them goes through.
    seen: Option<Session>,
    /// The id of the document shown; `None` while none is open.
    shown: Option<String>,
    /// The id of the document to show in its place, once listed.
    asked: Option<String>,
    /// The documents that showed, by their ids.
    opened: HashMap<String, Opened>,
    /// How a query and its results share the page, the same for each query.
    split: Entity<Split>,
    error: Option<String>,
    /// Whether the user sees the page.
    visible: bool,
    /// The listing on its way; a new one replaces it.
    listing: Option<Task<()>>,
    /// A query being opened or closed, or changed; one thing at a time.
    changing: Option<Task<()>>,
    /// What the query shown can run in, on its way.
    contexts: Option<Task<()>>,
}

/// A document that showed.
#[derive(Clone)]
enum Opened {
    Query(Entity<QueryDocument>),
    View(Entity<ViewPane>),
}

impl EventEmitter<Ask> for DocumentsView {}

impl DocumentsView {
    pub(super) fn new(machine: Entity<Machine>, target: Target, cx: &mut Context<Self>) -> Self {
        Self {
            machine,
            target,
            listed: None,
            seen: None,
            shown: None,
            asked: None,
            opened: HashMap::new(),
            split: Split::new(cx),
            error: None,
            visible: false,
            listing: None,
            changing: None,
            contexts: None,
        }
    }

    /// Show the document `id` when the page is next listed.
    pub(super) fn turn_to(&mut self, id: String) {
        self.asked = Some(id);
    }

    /// The user sees the page, or no longer: what they typed is sent as they leave it.
    pub(in crate::phone::project) fn set_shown(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible && !visible {
            self.send(cx);
        }
        self.visible = visible;
    }

    /// Send what was typed in the query shown.
    fn send(&self, cx: &mut Context<Self>) {
        if let Some(query) = self.query() {
            query.update(cx, |query, cx| query.send(cx));
        }
    }

    /// List the documents open there, and read the one shown.
    pub(in crate::phone::project) fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.target.clone();
        let listing = self.machine.read(cx).with_session(move |session| async move { Ok((data::documents(session.clone(), target).await?, session)) });
        self.listing = Some(cx.spawn_in(window, async move |this, cx| {
            let listed = listing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.listing = None;
                match listed {
                    Ok((listed, session)) => {
                        this.seen = Some(session);
                        this.error = None;
                        this.follow(listed, window, cx);
                    }
                    Err(err) => {
                        this.asked = None;
                        this.error = Some(format!("{err:#}"));
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Show the one of the documents `listed` they lead to, and forget those closed there.
    /// What was typed in another, and couldn't be sent, goes now.
    fn follow(&mut self, listed: Vec<Document>, window: &mut Window, cx: &mut Context<Self>) {
        let id = document_to_show(&listed, self.asked.take(), self.listed.as_deref(), self.shown.as_deref());
        self.opened.retain(|id, _| listed.iter().any(|document| document.id == *id));
        self.listed = Some(listed);
        for opened in self.opened.values() {
            if let Opened::Query(query) = opened
                && query.read(cx).has_unsent(cx)
            {
                query.update(cx, |query, cx| query.load(window, cx));
            }
        }
        self.shown = None;
        if let Some(id) = id {
            self.go_to(id, window, cx);
        }
    }

    /// Show the document `id`, one of those listed, as the machine has it.
    fn go_to(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = self.listed.iter().flatten().find(|document| document.id == id).cloned() else {
            return;
        };
        if self.shown.as_ref() != Some(&id) {
            self.send(cx);
        }
        self.shown = Some(id.clone());
        match self.opened.get(&id) {
            Some(Opened::Query(query)) => query.update(cx, |query, cx| query.load(window, cx)),
            Some(Opened::View(view)) => view.update(cx, |view, cx| view.load(cx)),
            None => {
                let opened = self.open(document, window, cx);
                self.opened.insert(id, opened);
            }
        }
        cx.notify();
    }

    /// `document`, made to show the first time.
    fn open(&self, document: Document, window: &mut Window, cx: &mut Context<Self>) -> Opened {
        let (machine, target, id) = (self.machine.clone(), self.target.clone(), document.id);
        match document.kind {
            DocumentKind::Query => {
                let query = cx.new(|cx| QueryDocument::new(machine, target, id, &document.title, self.split.clone(), window, cx));
                cx.observe(&query, |_, _, cx| cx.notify()).detach();
                cx.subscribe_in(&query, window, |this, _, CloseResults(view), window, cx| this.close_results(view.clone(), window, cx)).detach();
                Opened::Query(query)
            }
            DocumentKind::View => {
                let view = cx.new(|cx| ViewPane::document(machine, target, id, cx));
                cx.observe(&view, |_, _, cx| cx.notify()).detach();
                cx.subscribe_in(&view, window, |this, _, OpenStatements(text), window, cx| this.open_query(text.clone(), window, cx)).detach();
                Opened::View(view)
            }
        }
    }

    /// The document shown, unless another one is on its way in its place.
    fn document(&self) -> Option<&Document> {
        let shown = self.shown.as_ref().filter(|_| self.asked.is_none())?;
        self.listed.iter().flatten().find(|document| document.id == *shown)
    }

    /// The document shown, once it is one that shows.
    fn current(&self) -> Option<&Opened> {
        self.opened.get(&self.document()?.id)
    }

    /// The query shown, when the document shown is one.
    fn query(&self) -> Option<Entity<QueryDocument>> {
        match self.current()? {
            Opened::Query(query) => Some(query.clone()),
            Opened::View(_) => None,
        }
    }

    /// Open a query of `text`, in the database of the one shown, and show it.
    fn open_query(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let context = self.query().and_then(|query| query.read(cx).context().map(str::to_owned));
        let show = |this: &mut Self, id: String, window: &mut Window, cx: &mut Context<Self>| {
            this.turn_to(id);
            this.load(window, cx);
        };
        self.change(move |session, target| data::open_query(session, target, text, context), show, window, cx);
    }

    /// Close `document`, and show another.
    fn close(&mut self, document: Document, window: &mut Window, cx: &mut Context<Self>) {
        self.change(move |session, target| data::close(session, target, document), |this, (), window, cx| this.load(window, cx), window, cx);
    }

    /// Close the results of a run, one of whose views is `view`.
    fn close_results(&mut self, view: String, window: &mut Window, cx: &mut Context<Self>) {
        self.change(move |session, target| data::close_results(session, target, view), Self::read_query, window, cx);
    }

    /// Run the query shown in `context` from now on.
    fn choose_context(&mut self, context: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.document().map(|document| document.id.clone()) else {
            return;
        };
        self.change(move |session, target| data::set_query_context(session, target, id, context), Self::read_query, window, cx);
    }

    /// Read the query shown again, after it changed there.
    fn read_query(&mut self, (): (), window: &mut Window, cx: &mut Context<Self>) {
        if let Some(query) = self.query() {
            query.update(cx, |query, cx| query.load(window, cx));
        }
    }

    /// Ask the server to stop the query that runs, which then ends by itself.
    fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.change(data::cancel_query, |_, (), _, _| {}, window, cx);
    }

    /// Do `work`, which changes what is open there, through the connection it was listed
    /// through, then `done` with what it gave; one change at a time.
    fn change<T, F>(
        &mut self,
        work: impl FnOnce(Session, Target) -> F + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) where
        T: Send + 'static,
        F: Future<Output = Result<T>> + Send + 'static,
    {
        let (Some(seen), None) = (self.seen.clone(), &self.changing) else {
            return;
        };
        let target = self.target.clone();
        let changing = self.machine.read(cx).change(&seen, move |session| work(session, target));
        self.error = None;
        self.changing = Some(cx.spawn_in(window, async move |this, cx| {
            let changed = changing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.changing = None;
                match changed {
                    Ok(changed) => done(this, changed, window, cx),
                    Err(err) => this.error = Some(format!("{err:#}")),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Offer what the query shown can run in, as its server says now.
    fn offer_contexts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (target, asked_for) = (self.target.clone(), self.shown.clone());
        let asking = self.machine.read(cx).with_session(move |session| data::contexts(session, target));
        self.error = None;
        self.contexts = Some(cx.spawn_in(window, async move |this, cx| {
            let contexts = asking.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.contexts = None;
                match contexts {
                    Ok(contexts) if this.visible && this.shown == asked_for => this.contexts_menu(contexts, window, cx),
                    Ok(_) => {}
                    Err(err) => this.error = Some(format!("{err:#}")),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn contexts_menu(&self, contexts: Contexts, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity().downgrade();
        let chosen = self.query().and_then(|query| query.read(cx).context().map(str::to_owned));
        let entry = |context: String| {
            let view = view.clone();
            let icon = match chosen.as_ref() == Some(&context) {
                true => IconName::Check,
                false => IconName::Database,
            };
            PopupMenuItem::new(context.clone()).icon(icon).on_click(move |_, window, cx| {
                let _ = view.update(cx, |this, cx| this.choose_context(context.clone(), window, cx));
            })
        };
        open_menu(SheetHeader::new(contexts.context_label, IconName::Database), contexts.contexts.into_iter().map(entry).collect(), |_| {}, window, cx);
    }

    /// The menu of the documents open there, and what closes the one shown.
    fn documents_menu(&self, cx: &mut Context<Self>) -> impl Fn(&mut Window, &mut App) + 'static {
        let view = cx.entity().downgrade();
        let shown = self.document().cloned();
        let documents = self.listed.clone().unwrap_or_default();
        move |window, cx| {
            let entry = |document: &Document| {
                let (view, id) = (view.clone(), document.id.clone());
                let icon = match (shown.as_ref().is_some_and(|shown| shown.id == document.id), document.kind) {
                    (true, _) => IconName::Check,
                    (false, DocumentKind::Query) => IconName::FileCode,
                    (false, DocumentKind::View) => IconName::Table,
                };
                PopupMenuItem::new(document.title.clone()).icon(icon).on_click(move |_, window, cx| {
                    let _ = view.update(cx, |this, cx| this.go_to(id.clone(), window, cx));
                })
            };
            let mut entries: Vec<PopupMenuItem> = documents.iter().map(entry).collect();
            if let Some(document) = shown.clone() {
                let view = view.clone();
                entries.push(PopupMenuItem::separator());
                entries.push(PopupMenuItem::new(format!("Close {}", document.title)).icon(IconName::X).danger().on_click(move |_, window, cx| {
                    let _ = view.update(cx, |this, cx| this.close(document.clone(), window, cx));
                }));
            }
            open_menu(SheetHeader::new("Open documents", IconName::FileCode), entries, |_| {}, window, cx);
        }
    }

    /// Back, what the query shown runs in, a new query, Run, and the documents open there.
    fn header(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let query = self.query();
        let context = query.as_ref().map(|query| self.context_button(query, p, cx));
        let run = query.map(|query| self.run_button(query, p, cx));
        let new = ui::header_button("new-query", IconName::Plus, "New query", p).on_click(cx.listener(|this, _, window, cx| this.open_query(String::new(), window, cx)));
        let documents = self.document().map(|_| {
            let menu = self.documents_menu(cx);
            ui::header_button("open-documents", IconName::Ellipsis, "Open documents", p).on_click(move |_, window, cx| menu(window, cx))
        });
        let middle = h_flex().flex_1().min_w_0().justify_end().children(context);
        ui::header_row(Some(ui::back(cx)), middle, Some(h_flex().flex_none().gap_2().child(new).children(run).children(documents).into_any_element()))
    }

    /// The name of what `query` runs in, which offers the others.
    fn context_button(&self, query: &Entity<QueryDocument>, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let name = query.read(cx).context().unwrap_or("default").to_owned();
        let color = match self.contexts.is_some() || self.changing.is_some() {
            true => p.muted_foreground,
            false => p.foreground,
        };
        let content = h_flex()
            .min_w_0()
            .items_center()
            .gap_1()
            .px_2()
            .text_sm()
            .text_color(color)
            .child(div().min_w_0().truncate().child(name))
            .child(Icon::new(IconName::ChevronDown).small().flex_none().text_color(p.muted_foreground));
        let offer = cx.listener(|this, _, window, cx| this.offer_contexts(window, cx));
        pressable("query-context", content, TOUCH_TARGET, p.foreground, offer)
    }

    /// What runs `query`, or stops it, its icon in the desktop's colors.
    fn run_button(&self, query: Entity<QueryDocument>, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        if query.read(cx).is_running() {
            let stop = ui::colored_button("stop-query", IconName::Square, rgb(colors::ERROR).into(), "Stop", p).disabled(self.changing.is_some());
            return stop.on_click(cx.listener(|this, _, window, cx| this.stop(window, cx))).into_any_element();
        }
        let run = ui::colored_button("run-query", IconName::Play, rgb(colors::RUNNING).into(), "Run", p);
        run.on_click(move |_, window, cx| query.update(cx, |query, cx| query.run(window, cx))).into_any_element()
    }

    /// The title of the document shown, and whether something is being done with it.
    fn title(&self, p: &Palette, cx: &App) -> impl IntoElement + use<> {
        let title = SharedString::from(match self.document() {
            Some(document) => document.title.clone(),
            None => format!("{} · Query", self.target.project.name),
        });
        let doing = match self.current() {
            Some(Opened::Query(query)) if query.read(cx).is_running() => Some("Running…"),
            Some(Opened::Query(query)) if query.read(cx).is_reading(cx) => Some("Reading…"),
            Some(Opened::View(view)) if view.read(cx).is_busy() => Some("Working…"),
            _ => None,
        };
        h_flex()
            .flex_none()
            .px(p.gutter)
            .pb_2()
            .gap_2()
            .child(div().id("document-title").role(Role::Heading).aria_label(title.clone()).flex_1().min_w_0().truncate().font_semibold().text_color(p.foreground).child(title).test_support())
            .children(doing.map(|doing| ui::detail(doing, p.muted_foreground).id("document-doing").test_support()))
    }

    /// The document shown, or what to do while there is none.
    fn body(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        match self.current() {
            Some(Opened::Query(query)) => return query.clone().into_any_element(),
            Some(Opened::View(view)) => return view.clone().into_any_element(),
            None => {}
        }
        if self.listing.is_some() {
            return ui::page().child(ui::note("Loading…", p.muted_foreground, p)).into_any_element();
        }
        let empty = self.seen.is_some().then(|| {
            let new = ui::action("first-query", "New query", true, p).icon(IconName::Plus);
            let new = new.on_click(cx.listener(|this, _, window, cx| this.open_query(String::new(), window, cx)));
            v_flex().gap_3().child(ui::note("No query is open.", p.muted_foreground, p)).child(ui::actions().child(new))
        });
        ui::page().children(empty).into_any_element()
    }
}

/// The one of the documents `listed` to show, by its id: the one `asked` for; else the one
/// its code-code shows, when it went on to it since the listing `before`; else the one
/// `shown`; else the one its code-code shows, or the last.
fn document_to_show(listed: &[Document], asked: Option<String>, before: Option<&[Document]>, shown: Option<&str>) -> Option<String> {
    let active_of = |documents: &[Document]| documents.iter().find(|document| document.active).map(|document| document.id.clone());
    let active = active_of(listed);
    let went_on = active.clone().filter(|_| before.is_none_or(|before| active_of(before) != active));
    let last = listed.last().map(|document| document.id.clone());
    [asked, went_on, shown.map(str::to_owned), active, last].into_iter().flatten().find(|id| listed.iter().any(|document| document.id == *id))
}

impl Render for DocumentsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let guard = page_scroll_guard(SharedString::from(format!("document/{}", self.shown.as_deref().unwrap_or_default())), window, cx);
        let error = self.error.clone().map(|error| ui::note(error, p.danger, &p).id("documents-error").test_support());
        v_flex()
            .size_full()
            .child(guard)
            .child(self.header(&p, cx))
            .child(self.title(&p, cx))
            .children(error)
            .child(div().flex_1().min_h_0().child(self.body(&p, cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The queries `ids`, open where `active` shows.
    fn open(ids: &[&str], active: &str) -> Vec<Document> {
        ids.iter().map(|id| Document { id: (*id).to_owned(), title: "dbo.orders".to_owned(), kind: DocumentKind::Query, active: *id == active }).collect()
    }

    #[test]
    fn the_page_stays_on_a_document_until_another_shows_there_or_is_asked_for() {
        let before = open(&["1", "2"], "2");
        let show = |listed: &[Document], asked: Option<&str>, shown| document_to_show(listed, asked.map(str::to_owned), Some(&before), shown);
        assert_eq!(document_to_show(&before, None, None, None).as_deref(), Some("2"));
        assert_eq!(show(&before, None, Some("1")).as_deref(), Some("1"), "the user picked it on the phone");
        let agent = open(&["1", "2", "3"], "3");
        assert_eq!(show(&agent, None, Some("1")).as_deref(), Some("3"), "an agent opened another query");
        assert_eq!(show(&agent, Some("2"), Some("1")).as_deref(), Some("2"));
        assert_eq!(show(&open(&["1"], "1"), Some("2"), None).as_deref(), Some("1"), "the one asked for closed meanwhile");
        assert_eq!(show(&[], Some("2"), None), None);
    }
}
