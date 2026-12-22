//! The Query page: the text of one of the queries open there, written as in the editor of
//! the computer, and Run. What is typed goes to the machine at each pause, so that an
//! agent of the thread reads the same query; its results show on their own page.

use std::path::Path;
use std::time::Duration;

use anyhow::{Result, anyhow};
use code_code_core::document;
use code_code_document_ui::source_editor;
use code_code_remote_client::Session;
use code_code_touch_kit::{SheetHeader, open_menu};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Editor, EditorState, InputEvent};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{Disableable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, AsyncApp, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Subscription, Task,
    TestSupportExt as _, WeakEntity, Window, div,
};

use super::DataAsk;
use crate::machine::Machine;
use crate::phone::colors::Palette;
use crate::phone::{Ask, ui};
use crate::tools::Target;
use crate::tools::data::{self, Queries, Query};

/// How long a pause in typing sends what was typed.
const PAUSE: Duration = Duration::from_millis(500);

/// How often a query that takes long is asked about.
const POLL: Duration = Duration::from_secs(1);

/// The project's queries, one shown.
pub(in crate::phone::project) struct QueryView {
    machine: Entity<Machine>,
    target: Target,
    /// The queries open there and what they can run in; `None` before the first read.
    listed: Option<Queries>,
    /// The connection they were last read through, which what changes them goes through.
    seen: Option<Session>,
    /// The query shown; `None` while none is open.
    open: Option<Open>,
    /// The title of the query to show in its place, once read.
    asked: Option<String>,
    error: Option<String>,
    /// Whether the user sees the page.
    shown: bool,
    /// The reading on its way; a new one replaces it.
    reading: Option<Task<()>>,
    /// The pause in typing being waited for.
    pause: Option<Task<()>>,
    /// What was typed, on its way to the machine.
    sending: Option<Task<()>>,
    /// A query being opened or closed, or its database chosen.
    changing: Option<Task<()>>,
    /// What follows the query that runs to its end.
    running: Option<Task<()>>,
}

/// The query shown.
struct Open {
    document: String,
    /// What it runs in, when its machine says.
    context: Option<String>,
    editor: Entity<EditorState>,
    /// The text its machine has, as last read or sent.
    kept: String,
    _typed: Subscription,
}

impl Open {
    fn text(&self, cx: &App) -> String {
        self.editor.read(cx).value().to_string()
    }

    /// Its text, when its machine has another.
    fn unsent(&self, cx: &App) -> Option<String> {
        Some(self.text(cx)).filter(|text| *text != self.kept)
    }

    /// The part of its text selected, if any.
    fn selection(&self, cx: &App) -> Option<String> {
        Some(self.editor.read(cx).selected_text().to_string()).filter(|text| !text.trim().is_empty())
    }
}

/// What a read of the queries found, and the connection it went through.
struct Read {
    listed: Queries,
    query: Option<Query>,
    session: Session,
}

impl EventEmitter<Ask> for QueryView {}
impl EventEmitter<DataAsk> for QueryView {}

impl QueryView {
    pub(super) fn new(machine: Entity<Machine>, target: Target) -> Self {
        Self {
            machine,
            target,
            listed: None,
            seen: None,
            open: None,
            asked: None,
            error: None,
            shown: false,
            reading: None,
            pause: None,
            sending: None,
            changing: None,
            running: None,
        }
    }

    /// The query shown, unless another one is on its way in its place.
    fn current(&self) -> Option<&Open> {
        self.open.as_ref().filter(|_| self.asked.is_none())
    }

    /// Show the query titled `document` when the page is next read.
    pub(super) fn turn_to(&mut self, document: String) {
        self.asked = Some(document);
    }

    /// The user sees the page, or no longer: what they typed is sent as they leave it.
    pub(in crate::phone::project) fn set_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        if self.shown && !shown {
            self.send(cx);
        }
        self.shown = shown;
    }

    /// Read the queries open there and the one shown, once what was typed in it was sent.
    pub(in crate::phone::project) fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.send(cx);
        let sending = self.sending.take();
        self.reading = Some(cx.spawn_in(window, async move |this, cx| {
            if let Some(sending) = sending {
                sending.await;
            }
            let Ok(reading) = this.update(cx, |this, cx| this.read(cx)) else {
                return;
            };
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| this.read_done(read, window, cx));
        }));
        cx.notify();
    }

    /// The queries open there, with the one asked for, else the one shown, else the last.
    fn read(&self, cx: &App) -> impl Future<Output = Result<Read>> + 'static + use<> {
        let target = self.target.clone();
        let wanted = self.asked.clone().or_else(|| self.open.as_ref().map(|open| open.document.clone()));
        self.machine.read(cx).with_session(move |session| async move {
            let listed = data::queries(session.clone(), target.clone()).await?;
            let named = listed.queries.iter().find(|query| Some(&query.document) == wanted.as_ref()).or(listed.queries.last());
            let query = match named {
                Some(named) => Some(data::query(session.clone(), target, named.document.clone()).await?),
                None => None,
            };
            Ok(Read { listed, query, session })
        })
    }

    fn read_done(&mut self, read: Result<Read>, window: &mut Window, cx: &mut Context<Self>) {
        self.reading = None;
        self.asked = None;
        match read {
            Ok(read) => self.show(read, window, cx),
            Err(err) => self.error = Some(format!("{err:#}")),
        }
        cx.notify();
    }

    /// Show the query `read` found. What was typed in the one shown and couldn't be sent
    /// stays on the page while that query is open there.
    fn show(&mut self, read: Read, window: &mut Window, cx: &mut Context<Self>) {
        let Read { listed, query, session } = read;
        self.seen = Some(session);
        let typed_in = self.open.as_ref().filter(|open| open.unsent(cx).is_some()).map(|open| open.document.clone());
        let typed_in = typed_in.filter(|document| listed.queries.iter().any(|query| query.document == *document));
        self.listed = Some(listed);
        if typed_in.is_some() && typed_in != query.as_ref().map(|query| query.document.clone()) {
            return;
        }
        self.error = None;
        let Some(query) = query else {
            self.open = None;
            return;
        };
        let (document, running) = (query.document.clone(), query.running);
        match &mut self.open {
            Some(open) if open.document == query.document => {
                open.context = query.context;
                if typed_in.is_none() && open.text(cx) != query.text {
                    open.editor.update(cx, |editor, cx| editor.set_value(query.text.clone(), window, cx));
                }
                open.kept = query.text;
            }
            _ => self.open = Some(opened(query, window, cx)),
        }
        if typed_in.is_some() {
            self.send_after_pause(cx);
        }
        if running && self.running.is_none() {
            self.running = Some(cx.spawn(async move |this, cx| {
                let end = ended(&this, &document, cx).await;
                let _ = this.update(cx, |this, cx| this.ran(&document, end, cx));
            }));
        }
    }

    /// Send what was typed once the typing pauses.
    fn send_after_pause(&mut self, cx: &mut Context<Self>) {
        self.pause = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let _ = this.update(cx, |this, cx| this.send(cx));
        }));
    }

    /// Send what was typed in the query shown to its machine, unless it has it.
    fn send(&mut self, cx: &mut Context<Self>) {
        self.pause = None;
        let (Some(open), Some(seen)) = (&self.open, &self.seen) else {
            return;
        };
        let Some(text) = open.unsent(cx) else {
            return;
        };
        let (target, document) = (self.target.clone(), open.document.clone());
        let (named, sent) = (document.clone(), text.clone());
        let sending = self.machine.read(cx).change(seen, move |session| data::set_query_text(session, target, named, sent));
        self.sending = Some(cx.spawn(async move |this, cx| {
            let sent = sending.await;
            let _ = this.update(cx, |this, cx| {
                match (sent, &mut this.open) {
                    (Ok(()), Some(open)) if open.document == document => open.kept = text,
                    (Ok(()), _) => {}
                    (Err(err), _) => this.error = Some(format!("What you typed isn't on the machine: {err:#}")),
                }
                cx.notify();
            });
        }));
    }

    /// Run what is selected in the query shown, else all of it, once its machine has it.
    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(open), None) = (&self.open, &self.running) else {
            return;
        };
        let (document, text, only) = (open.document.clone(), open.text(cx), open.selection(cx));
        self.error = None;
        self.send(cx);
        let sending = self.sending.take();
        self.running = Some(cx.spawn(async move |this, cx| {
            if let Some(sending) = sending {
                sending.await;
            }
            let Ok(Some(starting)) = this.update(cx, |this, cx| this.start(&document, &text, only, cx)) else {
                return;
            };
            let end = match starting.await {
                Ok(true) => Ok(()),
                Ok(false) => ended(&this, &document, cx).await,
                Err(err) => Err(err),
            };
            let _ = this.update(cx, |this, cx| this.ran(&document, end, cx));
        }));
        window.blur(cx);
        cx.notify();
    }

    /// Start the query titled `document`, or `only` a part of it, unless `text`, what the
    /// user asked to run, isn't what its machine has: the page says why.
    fn start(&mut self, document: &str, text: &str, only: Option<String>, cx: &mut Context<Self>) -> Option<Task<Result<bool>>> {
        let kept = self.open.as_ref().is_some_and(|open| open.document == document && open.kept == text);
        let Some(seen) = self.seen.clone().filter(|_| kept) else {
            self.running = None;
            self.error.get_or_insert_with(|| "The query changed on the computer meanwhile: look at it, then run it again.".to_owned());
            cx.notify();
            return None;
        };
        let (target, document) = (self.target.clone(), document.to_owned());
        let starting = self.machine.read(cx).change(&seen, move |session| data::run_query(session, target, document, only));
        Some(cx.spawn(async move |_, _| starting.await))
    }

    /// The query titled `document` ended as `end` says: its results show, when the user is
    /// still looking at it.
    fn ran(&mut self, document: &str, end: Result<()>, cx: &mut Context<Self>) {
        self.running = None;
        match end {
            Ok(()) if self.shown && self.open.as_ref().is_some_and(|open| open.document == document) => cx.emit(DataAsk::Results(document.to_owned())),
            Ok(()) => {}
            Err(err) => self.error = Some(format!("{err:#}")),
        }
        cx.notify();
    }

    /// Ask the server to stop the query that runs, which then ends by itself.
    fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.change(data::cancel_query, |_, (), _, _| {}, window, cx);
    }

    /// Open an empty query, in the database of the one shown, and show it.
    fn open_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let context = self.open.as_ref().and_then(|open| open.context.clone());
        let show = |this: &mut Self, query: data::OpenQuery, window: &mut Window, cx: &mut Context<Self>| this.go_to(query.document, window, cx);
        self.change(move |session, target| data::open_query(session, target, context), show, window, cx);
    }

    /// Close the query shown, and show another.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = self.open.as_ref().map(|open| open.document.clone()) else {
            return;
        };
        let closed = |this: &mut Self, (), window: &mut Window, cx: &mut Context<Self>| {
            this.open = None;
            this.load(window, cx);
        };
        self.change(move |session, target| data::close_query(session, target, document), closed, window, cx);
    }

    /// Run the query shown in `context` from now on.
    fn choose_context(&mut self, context: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = self.open.as_ref().map(|open| open.document.clone()) else {
            return;
        };
        let (named, chosen) = (document.clone(), context.clone());
        let show = move |this: &mut Self, (), _: &mut Window, _: &mut Context<Self>| {
            if let Some(open) = this.open.as_mut().filter(|open| open.document == document) {
                open.context = Some(context);
            }
        };
        self.change(move |session, target| data::set_query_context(session, target, named, chosen), show, window, cx);
    }

    /// Show the query titled `document`.
    fn go_to(&mut self, document: String, window: &mut Window, cx: &mut Context<Self>) {
        self.turn_to(document);
        self.load(window, cx);
    }

    /// Do `work`, which changes the queries there, through the connection they were read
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

    /// The menu of what the query shown can run in.
    fn contexts_menu(&self, cx: &mut Context<Self>) -> impl Fn(&mut Window, &mut App) + 'static {
        let view = cx.entity().downgrade();
        let chosen = self.open.as_ref().and_then(|open| open.context.clone());
        let Queries { context_label, contexts, .. } = self.listed.clone().unwrap_or_default();
        move |window, cx| {
            let entry = |context: &String| {
                let (view, picked) = (view.clone(), context.clone());
                let icon = match chosen.as_ref() == Some(context) {
                    true => IconName::Check,
                    false => IconName::Database,
                };
                PopupMenuItem::new(context.clone()).icon(icon).on_click(move |_, window, cx| {
                    let _ = view.update(cx, |this, cx| this.choose_context(picked.clone(), window, cx));
                })
            };
            open_menu(SheetHeader::new(context_label.clone(), IconName::Database), contexts.iter().map(entry).collect(), |_| {}, window, cx);
        }
    }

    /// The menu of the queries open there, and what closes the one shown.
    fn queries_menu(&self, cx: &mut Context<Self>) -> impl Fn(&mut Window, &mut App) + 'static {
        let view = cx.entity().downgrade();
        let shown = self.open.as_ref().map(|open| open.document.clone());
        let queries = self.listed.clone().unwrap_or_default().queries;
        move |window, cx| {
            let mut entries: Vec<PopupMenuItem> = Vec::new();
            for query in &queries {
                let (view, document) = (view.clone(), query.document.clone());
                let icon = match shown.as_ref() == Some(&query.document) {
                    true => IconName::Check,
                    false => IconName::FileCode,
                };
                entries.push(PopupMenuItem::new(query.document.clone()).icon(icon).on_click(move |_, window, cx| {
                    let _ = view.update(cx, |this, cx| this.go_to(document.clone(), window, cx));
                }));
            }
            if let Some(document) = &shown {
                let view = view.clone();
                entries.push(PopupMenuItem::separator());
                entries.push(PopupMenuItem::new(format!("Close {document}")).icon(IconName::X).danger().on_click(move |_, window, cx| {
                    let _ = view.update(cx, |this, cx| this.close(window, cx));
                }));
            }
            open_menu(SheetHeader::new("Open queries", IconName::FileCode), entries, |_| {}, window, cx);
        }
    }

    /// What the query shown runs in, and the button that runs or stops it.
    fn controls(&self, open: &Open, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let label = self.listed.as_ref().map(|listed| listed.context_label.clone()).unwrap_or_default();
        let contexts = self.contexts_menu(cx);
        let context = ui::action("query-context", open.context.clone().unwrap_or(label), false, p).icon(IconName::Database).w_full();
        let context = context.disabled(self.changing.is_some()).on_click(move |_, window, cx| contexts(window, cx));
        let run = match &self.running {
            Some(_) => ui::action("stop-query", "Stop", false, p).icon(IconName::Square).disabled(self.changing.is_some()).on_click(cx.listener(|this, _, window, cx| this.stop(window, cx))),
            None => ui::action("run-query", "Run", true, p).icon(IconName::Play).on_click(cx.listener(|this, _, window, cx| this.run(window, cx))),
        };
        h_flex().flex_none().px(p.gutter).pb_2().gap_2().child(div().flex_1().min_w_0().child(context)).child(run)
    }

    /// The query shown under its controls, or what to do while there is none.
    fn body(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        if let Some(open) = self.current() {
            let editor = Editor::new(&open.editor).bordered(false).aria_label("Query").size_full();
            let editor = div().id("query-text").flex_1().min_h_0().child(editor).test_support();
            return v_flex().flex_1().min_h_0().child(self.controls(open, p, cx)).children(self.notes(p)).child(editor).into_any_element();
        }
        if self.reading.is_some() {
            return ui::page().child(ui::note("Loading…", p.muted_foreground, p)).into_any_element();
        }
        let empty = self.seen.is_some().then(|| {
            let new = ui::action("first-query", "New query", true, p).icon(IconName::Plus).on_click(cx.listener(|this, _, window, cx| this.open_new(window, cx)));
            v_flex().gap_3().child(ui::note("No query is open.", p.muted_foreground, p)).child(ui::actions().child(new))
        });
        ui::page().children(self.notes(p)).children(empty).into_any_element()
    }

    /// That the query runs, and what went wrong.
    fn notes(&self, p: &Palette) -> Vec<AnyElement> {
        let running = self.running.as_ref().map(|_| ui::note("Running…", p.warning, p).into_any_element());
        let error = self.error.clone().map(|error| ui::note(error, p.danger, p).id("query-error").test_support().into_any_element());
        running.into_iter().chain(error).collect()
    }
}

/// `query` to show, its text in an editor of its own.
fn opened(query: Query, window: &mut Window, cx: &mut Context<QueryView>) -> Open {
    let language = document::language_for(Path::new(&query.document));
    let editor = cx.new(|cx| source_editor(language, query.text.clone(), window, cx).line_number(false).soft_wrap(true));
    let typed = cx.subscribe(&editor, |this, _, event: &InputEvent, cx| {
        if let InputEvent::Change = event {
            this.send_after_pause(cx);
        }
    });
    Open { document: query.document, context: query.context, editor, kept: query.text, _typed: typed }
}

/// Wait until the query titled `document` no longer runs, asking every [`POLL`]; why it failed.
async fn ended(this: &WeakEntity<QueryView>, document: &str, cx: &mut AsyncApp) -> Result<()> {
    loop {
        cx.background_executor().timer(POLL).await;
        let asking = this.update(cx, |this, cx| {
            let (target, document) = (this.target.clone(), document.to_owned());
            this.machine.read(cx).with_session(move |session| data::query(session, target, document))
        })?;
        let query = asking.await?;
        if query.running {
            continue;
        }
        return match query.error {
            Some(error) => Err(anyhow!(error)),
            None => Ok(()),
        };
    }
}

impl Render for QueryView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let title = match (&self.asked, &self.open) {
            (Some(document), _) => document.clone(),
            (None, Some(open)) => open.document.clone(),
            (None, None) => format!("{} · Query", self.target.project.name),
        };
        let queries = self.current().map(|_| {
            let menu = self.queries_menu(cx);
            ui::header_button("open-queries", IconName::Ellipsis, "Open queries", &p).on_click(move |_, window, cx| menu(window, cx))
        });
        let new = ui::header_button("new-query", IconName::Plus, "New query", &p).on_click(cx.listener(|this, _, window, cx| this.open_new(window, cx)));
        let end = h_flex().flex_none().gap_2().children(queries).child(new);
        v_flex().size_full().child(ui::header(Some(ui::back(cx)), title, Some(end.into_any_element()), &p)).child(self.body(&p, cx))
    }
}
