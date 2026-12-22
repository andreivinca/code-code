//! One of the queries open there: its text, written as in the editor of the computer, over
//! the results of its last run. What is typed goes to the machine at each pause, so that an
//! agent of the thread reads the same query.

use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use anyhow::{Result, anyhow};
use code_code_core::document;
use code_code_document_ui::source_editor;
use code_code_remote_client::Session;
use code_code_touch_kit::{Split, split};
use code_code_view_ui::{Pointer, ResultTab, ResultsPanel};
use gpui_kit::component::input::{Editor, EditorState, InputEvent};
use gpui_kit::component::v_flex;
use gpui_kit::{
    AnyElement, App, AppContext as _, AsyncApp, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, Styled as _, Subscription, Task,
    TestSupportExt as _, WeakEntity, Window, div,
};

use super::pane::ViewPane;
use crate::machine::Machine;
use crate::phone::colors::Palette;
use crate::phone::ui;
use crate::tools::Target;
use crate::tools::data::{self, Query, ResultKind, RunResult};

/// How long a pause in typing sends what was typed.
const PAUSE: Duration = Duration::from_millis(500);

/// How often a query that takes long is asked about.
const POLL: Duration = Duration::from_secs(1);

/// The query `id` there.
pub(super) struct QueryDocument {
    machine: Entity<Machine>,
    target: Target,
    id: String,
    /// What it runs in, when its machine says.
    context: Option<String>,
    editor: Entity<EditorState>,
    /// The text its machine has, as last read or sent; `None` before the first read.
    kept: Option<String>,
    /// The connection it was last read through, which what changes it goes through.
    seen: Option<Session>,
    results: Results,
    /// How its text and its results share the page.
    split: Entity<Split>,
    error: Option<String>,
    /// The reading on its way; a new one replaces it.
    reading: Option<Task<()>>,
    /// The pause in typing being waited for.
    pause: Option<Task<()>>,
    /// What was typed, on its way to the machine.
    sending: Option<Task<()>>,
    /// What follows its run to its end.
    running: Option<Task<()>>,
    _typed: Subscription,
}

/// What its last run left.
#[derive(Default)]
struct Results {
    listed: Vec<RunResult>,
    /// Which of them is shown.
    active: usize,
    /// Those that showed, by the names of their views.
    panes: HashMap<String, Entity<ViewPane>>,
}

impl Results {
    /// Take `listed`: the one shown stays while it is there, else the one that failed
    /// shows, else the first.
    fn take(&mut self, listed: Vec<RunResult>) {
        let shown = self.listed.get(self.active).and_then(|shown| listed.iter().position(|result| result.view == shown.view));
        let failed = listed.iter().position(|result| result.error.is_some());
        self.active = shown.or(failed).unwrap_or(0);
        self.panes.retain(|view, _| listed.iter().any(|result| result.view == *view));
        self.listed = listed;
    }

    /// Which is shown; `None` while there are none.
    fn shown(&self) -> Option<&RunResult> {
        self.listed.get(self.active)
    }

    /// The view of the one shown, once it is read.
    fn pane(&self) -> Option<&Entity<ViewPane>> {
        self.panes.get(&self.shown()?.view)
    }
}

/// The user asks to close the results of a run, one of whose views is named so.
pub(super) struct CloseResults(pub(super) String);

impl EventEmitter<CloseResults> for QueryDocument {}

impl QueryDocument {
    /// The query `id`, titled `title`, read now.
    pub(super) fn new(machine: Entity<Machine>, target: Target, id: String, title: &str, split: Entity<Split>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let language = document::language_for(Path::new(title));
        let editor = cx.new(|cx| source_editor(language, String::new(), window, cx).soft_wrap(true));
        let typed = cx.subscribe(&editor, |this, _, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                this.send_after_pause(cx);
            }
        });
        let mut query = Self {
            machine,
            target,
            id,
            context: None,
            editor,
            kept: None,
            seen: None,
            results: Results::default(),
            split,
            error: None,
            reading: None,
            pause: None,
            sending: None,
            running: None,
            _typed: typed,
        };
        query.load(window, cx);
        query
    }

    /// What it runs in, when its machine says.
    pub(super) fn context(&self) -> Option<&str> {
        self.context.as_deref()
    }

    pub(super) fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// Whether the result shown is still being read.
    pub(super) fn is_reading(&self, cx: &App) -> bool {
        self.results.pane().is_some_and(|pane| pane.read(cx).is_busy())
    }

    fn text(&self, cx: &App) -> String {
        self.editor.read(cx).value().to_string()
    }

    /// Its text, when its machine has another.
    fn unsent(&self, cx: &App) -> Option<String> {
        let kept = self.kept.as_ref()?;
        Some(self.text(cx)).filter(|text| text != kept)
    }

    pub(super) fn has_unsent(&self, cx: &App) -> bool {
        self.unsent(cx).is_some()
    }

    /// The part of its text selected, if any.
    fn selection(&self, cx: &App) -> Option<String> {
        Some(self.editor.read(cx).selected_text().to_string()).filter(|text| !text.trim().is_empty())
    }

    /// Read it as the machine has it, once what was typed in it was sent.
    pub(super) fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
            let _ = this.update_in(cx, |this, window, cx| {
                this.reading = None;
                match read {
                    Ok((query, session)) => this.show(query, session, window, cx),
                    Err(err) => this.error = Some(format!("{err:#}")),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn read(&self, cx: &App) -> impl Future<Output = Result<(Query, Session)>> + 'static + use<> {
        let (target, id) = (self.target.clone(), self.id.clone());
        self.machine.read(cx).with_session(move |session| async move { Ok((data::query(session.clone(), target, id).await?, session)) })
    }

    /// Show `query`, as read through `session`. What was typed and couldn't be sent stays,
    /// to be sent now.
    fn show(&mut self, query: Query, session: Session, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        self.seen = Some(session);
        self.context = query.context;
        let typed = self.has_unsent(cx);
        if !typed && self.text(cx) != query.text {
            self.editor.update(cx, |editor, cx| editor.set_value(query.text.clone(), window, cx));
        }
        self.kept = Some(query.text);
        if typed {
            self.send_after_pause(cx);
        }
        self.results.take(query.results);
        self.open_result(cx);
        if query.running && self.running.is_none() {
            self.running = Some(cx.spawn_in(window, async move |this, cx| {
                let end = ended(&this, cx).await;
                let _ = this.update_in(cx, |this, window, cx| this.ran(end, window, cx));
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

    /// Send what was typed to its machine, unless it has it.
    pub(super) fn send(&mut self, cx: &mut Context<Self>) {
        self.pause = None;
        let (Some(text), Some(seen)) = (self.unsent(cx), &self.seen) else {
            return;
        };
        let (target, id, sent) = (self.target.clone(), self.id.clone(), text.clone());
        let sending = self.machine.read(cx).change(seen, move |session| data::set_query_text(session, target, id, sent));
        self.sending = Some(cx.spawn(async move |this, cx| {
            let sent = sending.await;
            let _ = this.update(cx, |this, cx| {
                match sent {
                    Ok(()) => this.kept = Some(text),
                    Err(err) => this.error = Some(format!("What you typed isn't on the machine: {err:#}")),
                }
                cx.notify();
            });
        }));
    }

    /// Run what is selected in it, else all of it, once its machine has it.
    pub(super) fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.running.is_some() || self.kept.is_none() {
            return;
        }
        let (text, only) = (self.text(cx), self.selection(cx));
        self.error = None;
        self.send(cx);
        let sending = self.sending.take();
        self.running = Some(cx.spawn_in(window, async move |this, cx| {
            if let Some(sending) = sending {
                sending.await;
            }
            let Ok(Some(starting)) = this.update(cx, |this, cx| this.start(&text, only, cx)) else {
                return;
            };
            let end = match starting.await {
                Ok(true) => Ok(()),
                Ok(false) => ended(&this, cx).await,
                Err(err) => Err(err),
            };
            let _ = this.update_in(cx, |this, window, cx| this.ran(end, window, cx));
        }));
        window.blur(cx);
        cx.notify();
    }

    /// Start it, or `only` a part of it, unless `text`, what the user asked to run, isn't
    /// what its machine has: the page says why.
    fn start(&mut self, text: &str, only: Option<String>, cx: &mut Context<Self>) -> Option<impl Future<Output = Result<bool>> + 'static + use<>> {
        let kept = self.kept.as_deref() == Some(text);
        let Some(seen) = self.seen.clone().filter(|_| kept) else {
            self.running = None;
            self.error.get_or_insert_with(|| "The query changed on the computer meanwhile: look at it, then run it again.".to_owned());
            cx.notify();
            return None;
        };
        let (target, id) = (self.target.clone(), self.id.clone());
        Some(self.machine.read(cx).change(&seen, move |session| data::run_query(session, target, id, only)))
    }

    /// Its run ended as `end` says: what it left is read.
    fn ran(&mut self, end: Result<()>, window: &mut Window, cx: &mut Context<Self>) {
        self.running = None;
        match end {
            Ok(()) => self.load(window, cx),
            Err(err) => self.error = Some(format!("{err:#}")),
        }
        cx.notify();
    }

    fn select_result(&mut self, index: usize, cx: &mut Context<Self>) {
        self.results.active = index;
        self.open_result(cx);
        cx.notify();
    }

    /// Read the result shown, the first time it is.
    fn open_result(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.results.shown().map(|result| result.view.clone()) else {
            return;
        };
        if self.results.panes.contains_key(&view) {
            return;
        }
        let pane = cx.new(|cx| ViewPane::result(self.machine.clone(), self.target.clone(), view.clone(), cx));
        cx.observe(&pane, |_, _, cx| cx.notify()).detach();
        self.results.panes.insert(view, pane);
    }

    /// The results of its last run, as the desktop shows them; `None` before it runs and
    /// once they are closed.
    fn results(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let shown = self.results.shown()?.view.clone();
        let tabs = self.results.listed.iter().map(|result| ResultTab {
            title: result.title.clone(),
            grid: result.kind == ResultKind::Grid,
            status: result.error.clone().unwrap_or_else(|| result.status.clone()),
            failed: result.error.is_some(),
        });
        let (selecting, closing) = (cx.weak_entity(), cx.weak_entity());
        let panel = ResultsPanel {
            tabs: tabs.collect(),
            active: Some(self.results.active),
            pointer: Pointer::Finger,
            shown: self.results.pane().cloned().map(IntoElement::into_any_element),
            on_select: Rc::new(move |index, _, cx| {
                let _ = selecting.update(cx, |this, cx| this.select_result(index, cx));
            }),
            on_close: Rc::new(move |_, cx| {
                let _ = closing.update(cx, |_, cx| cx.emit(CloseResults(shown.clone())));
            }),
        };
        Some(panel.into_any_element())
    }
}

/// Wait until `query` no longer runs, asking every [`POLL`]; why it failed.
async fn ended(query: &WeakEntity<QueryDocument>, cx: &mut AsyncApp) -> Result<()> {
    loop {
        cx.background_executor().timer(POLL).await;
        let (read, _) = query.update(cx, |query, cx| query.read(cx))?.await?;
        if read.running {
            continue;
        }
        return match read.error {
            Some(error) => Err(anyhow!(error)),
            None => Ok(()),
        };
    }
}

impl Render for QueryDocument {
    /// Its text over its results, which leave their room to the keyboard while it is open.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let error = self.error.clone().map(|error| ui::note(error, p.danger, &p).id("query-error").test_support());
        let page = v_flex().size_full().children(error);
        if self.kept.is_none() {
            return page.children(self.reading.as_ref().map(|_| ui::note("Loading…", p.muted_foreground, &p)));
        }
        let editor = Editor::new(&self.editor).bordered(false).aria_label("Query").size_full();
        let editor = div().id("query-text").size_full().border_t_1().border_color(p.border).child(editor).test_support();
        let typing = window.insets().ime.bottom > Pixels::ZERO;
        let results = self.results(cx).filter(|_| !typing);
        let body = match results {
            Some(results) => split(&self.split, editor, results, p.muted_foreground, cx).into_any_element(),
            None => editor.into_any_element(),
        };
        page.child(div().flex_1().min_h_0().child(body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Results of these views, each `name` or `name!` for one that failed.
    fn listed(views: &[&str]) -> Vec<RunResult> {
        let result = |view: &&str| RunResult {
            view: view.trim_end_matches('!').to_owned(),
            title: "Results".to_owned(),
            kind: ResultKind::Grid,
            status: String::new(),
            error: view.ends_with('!').then(|| "It failed".to_owned()),
        };
        views.iter().map(result).collect()
    }

    #[test]
    fn a_run_shows_what_failed_first_and_the_one_picked_stays() {
        let mut results = Results::default();
        assert!(results.shown().is_none());
        results.take(listed(&["a", "b!"]));
        assert_eq!(results.active, 1);
        results.active = 0;
        results.take(listed(&["a", "b!"]));
        assert_eq!(results.active, 0, "the one the user picked");
        results.take(listed(&["c", "d"]));
        assert_eq!(results.active, 0);
        results.take(Vec::new());
        assert!(results.shown().is_none());
    }
}
