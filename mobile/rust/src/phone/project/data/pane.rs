//! A grid or a text of the machine's, drawn as the desktop draws it ([`PluginView`]) from a
//! copy kept here. All its rows are read; a change of them shows at once and goes to the
//! machine, one after the other.

use std::cell::RefCell;
use std::rc::Rc;

use anyhow::Result;
use code_code_core::plugin::export::ExportFormat;
use code_code_core::plugin::view::{View, ViewBody};
use code_code_core::workspace::GridEdit;
use code_code_remote_client::Session;
use code_code_touch_kit::{TextFile, save_text};
use code_code_view_ui::{PluginView, PluginViewEvent, Pointer, ViewSource, exported};
use gpui_kit::component::v_flex;
use gpui_kit::{
    App, AppContext as _, AsyncApp, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Subscription, Task, TestSupportExt as _,
    WeakEntity, Window, div,
};

use crate::machine::Machine;
use crate::phone::colors::Palette;
use crate::phone::ui;
use crate::tools::Target;
use crate::tools::data::{self, ViewRows};

/// How many rows are read first, for the view to show soon.
const FIRST_ROWS: usize = 100;

/// How many of the rows after them are read at once.
const MORE_ROWS: usize = 500;

/// The view named `name` there, and the copy of it kept here.
pub(super) struct ViewPane {
    machine: Entity<Machine>,
    target: Target,
    name: String,
    copy: ViewCopy,
    view: Entity<PluginView<ViewCopy>>,
    /// The connection it was read through, which its changes go through.
    seen: Option<Session>,
    error: Option<String>,
    /// Its rows on their way; reading them again replaces it.
    reading: Option<Task<()>>,
    /// The last of its changes on their way, which waits for those before it: whether they
    /// were all made.
    changing: Option<Task<bool>>,
    /// How many changes are on their way.
    changes: usize,
    _asked: Subscription,
}

/// The user asks to open these statements as a query: what applying the changes does.
pub(super) struct OpenStatements(pub(super) String);

impl EventEmitter<OpenStatements> for ViewPane {}

/// A view as last read, its later changes made in it too.
#[derive(Clone)]
struct ViewCopy {
    name: Rc<str>,
    /// Whether it is a document of its own, else a query's result.
    document: bool,
    held: Rc<RefCell<Held>>,
}

#[derive(Default)]
struct Held {
    /// `None` until its first rows are read.
    view: Option<View>,
    /// Whether all its rows are read.
    complete: bool,
}

impl ViewSource for ViewCopy {
    fn read<R>(&self, read: impl FnOnce(&View) -> R) -> Option<R> {
        self.held.borrow().view.as_ref().map(read)
    }

    fn id(&self) -> String {
        self.name.to_string()
    }

    fn refreshes(&self) -> bool {
        self.document
    }

    fn complete(&self) -> bool {
        self.held.borrow().complete
    }
}

impl ViewPane {
    /// The document `id`, which shows a view of its own.
    pub(super) fn document(machine: Entity<Machine>, target: Target, id: String, cx: &mut Context<Self>) -> Self {
        Self::new(machine, target, id, true, cx)
    }

    /// The view named `name` that a query's run left.
    pub(super) fn result(machine: Entity<Machine>, target: Target, name: String, cx: &mut Context<Self>) -> Self {
        Self::new(machine, target, name, false, cx)
    }

    fn new(machine: Entity<Machine>, target: Target, name: String, document: bool, cx: &mut Context<Self>) -> Self {
        let copy = ViewCopy { name: name.as_str().into(), document, held: Rc::default() };
        let view = cx.new(|cx| PluginView::new(copy.clone(), Pointer::Finger, cx));
        let asked = cx.subscribe(&view, |this, _, event, cx| this.on_view_event(event, cx));
        let mut pane = Self { machine, target, name, copy, view, seen: None, error: None, reading: None, changing: None, changes: 0, _asked: asked };
        pane.load(cx);
        pane
    }

    /// Whether it is being read or changed.
    pub(super) fn is_busy(&self) -> bool {
        self.reading.is_some() || self.changes > 0
    }

    /// Read it again, as the machine has it, unless changes of it are on their way: it is
    /// read after them.
    pub(super) fn load(&mut self, cx: &mut Context<Self>) {
        if self.changes == 0 {
            self.error = None;
            self.read(cx);
        }
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        self.reading = Some(cx.spawn(async move |this, cx| {
            let read = read_whole(&this, cx).await;
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                if let Err(err) = read {
                    this.error = Some(format!("{err:#}"));
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Its rows from `offset`, at most `limit`, and the connection they were read through.
    fn rows(&self, offset: usize, limit: usize, cx: &App) -> impl Future<Output = Result<(ViewRows, Session)>> + 'static + use<> {
        let (target, name) = (self.target.clone(), self.name.clone());
        self.machine.read(cx).with_session(move |session| async move { Ok((data::view(session.clone(), target, name, offset, limit).await?, session)) })
    }

    /// Show `view`, whose rows are all there when `complete`. What shows already stays until
    /// they are, for the rows not to go and come back.
    fn show(&mut self, view: &View, complete: bool, session: Session, cx: &mut Context<Self>) {
        self.seen = Some(session);
        let mut held = self.copy.held.borrow_mut();
        if complete || held.view.is_none() {
            *held = Held { view: Some(view.clone()), complete };
        }
        cx.notify();
    }

    fn on_view_event(&mut self, event: &PluginViewEvent, cx: &mut Context<Self>) {
        match event {
            PluginViewEvent::Edit(edits) => self.edit(edits.clone(), cx),
            PluginViewEvent::Apply => self.change(data::apply_view_changes, |(), _| {}, cx),
            PluginViewEvent::Refresh => self.change(data::refresh_view, |(), _| {}, cx),
            PluginViewEvent::Preview => self.change(data::view_changes, |statements, cx| cx.emit(OpenStatements(statements)), cx),
            PluginViewEvent::Export(format) => self.export(*format, cx),
            PluginViewEvent::Refused(error) => {
                self.error = Some(format!("{error:#}"));
                cx.notify();
            }
        }
    }

    /// Change the rows here, then there.
    fn edit(&mut self, edits: Vec<GridEdit>, cx: &mut Context<Self>) {
        let edited = self.copy.held.borrow_mut().view.as_mut().and_then(View::grid_mut).map(|grid| GridEdit::apply_all(edits.clone(), grid));
        match edited {
            Some(Ok(())) => self.change(move |session, target, name| data::edit_view(session, target, name, edits), |(), _| {}, cx),
            Some(Err(err)) => self.error = Some(format!("{err:#}")),
            None => {}
        }
        cx.notify();
    }

    /// Do `work` there once the changes before it are made, then `done` with what it gave;
    /// not when one of them failed. The view is read again after the last one.
    fn change<T, F>(&mut self, work: impl FnOnce(Session, Target, String) -> F + Send + 'static, done: impl FnOnce(T, &mut Context<Self>) + 'static, cx: &mut Context<Self>)
    where
        T: Send + 'static,
        F: Future<Output = Result<T>> + Send + 'static,
    {
        let Some(seen) = self.seen.clone() else {
            return;
        };
        let before = self.changing.take();
        if before.is_none() {
            self.error = None;
        }
        let (target, name) = (self.target.clone(), self.name.clone());
        self.reading = None;
        self.changes += 1;
        self.changing = Some(cx.spawn(async move |this, cx| {
            if let Some(before) = before
                && !before.await
            {
                return this.update(cx, |this, cx| this.changed(false, cx)).unwrap_or(false);
            }
            let Ok(changing) = this.update(cx, |this, cx| this.machine.read(cx).change(&seen, move |session| work(session, target, name))) else {
                return false;
            };
            let changed = changing.await;
            let ended = this.update(cx, |this, cx| {
                let made = changed.is_ok();
                match changed {
                    Ok(changed) => done(changed, cx),
                    Err(err) => this.error = Some(format!("{err:#}")),
                }
                this.changed(made, cx)
            });
            ended.unwrap_or(false)
        }));
        cx.notify();
    }

    /// One of the changes ended, `made` or not, which it gives back; after the last one the
    /// view is read again.
    fn changed(&mut self, made: bool, cx: &mut Context<Self>) -> bool {
        self.changes -= 1;
        if self.changes == 0 {
            self.changing = None;
            self.read(cx);
        }
        made
    }

    /// Save its grid in `format` where the user picks.
    fn export(&mut self, format: ExportFormat, cx: &mut Context<Self>) {
        let Some((text, name)) = self.copy.read(|view| exported(view, format, None)).flatten() else {
            return;
        };
        let saving = save_text(TextFile { name, mime_type: format.mime_type(), extension: format.extension(), text }, cx);
        cx.spawn(async move |this, cx| {
            if let Err(err) = saving.await {
                let _ = this.update(cx, |this, cx| {
                    this.error = Some(format!("The rows couldn't be saved: {err:#}"));
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

/// Read the view of `pane` whole, showing its first rows as soon as they come.
async fn read_whole(pane: &WeakEntity<ViewPane>, cx: &mut AsyncApp) -> Result<()> {
    let (first, session) = pane.update(cx, |pane, cx| pane.rows(0, FIRST_ROWS, cx))?.await?;
    let ViewRows { mut view, total } = first;
    let mut complete = rows_of(&view) >= total;
    pane.update(cx, |pane, cx| pane.show(&view, complete, session, cx))?;
    while !complete {
        let offset = rows_of(&view);
        let (more, session) = pane.update(cx, |pane, cx| pane.rows(offset, MORE_ROWS, cx))?.await?;
        if let (Some(grid), ViewBody::Grid(more)) = (view.grid_mut(), more.view.body) {
            grid.rows.extend(more.rows);
        }
        let read = rows_of(&view);
        complete = read >= more.total || read == offset;
        if complete {
            pane.update(cx, |pane, cx| pane.show(&view, complete, session, cx))?;
        }
    }
    Ok(())
}

/// How many rows of `view` are read; none for a text.
fn rows_of(view: &View) -> usize {
    view.grid().map_or(0, |grid| grid.rows.len())
}

impl Render for ViewPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let error = self.error.clone().map(|error| ui::note(error, p.danger, &p).id("view-error").test_support());
        let loading = (self.copy.held.borrow().view.is_none() && self.reading.is_some()).then(|| ui::note("Loading…", p.muted_foreground, &p));
        v_flex().size_full().children(error).children(loading).child(div().flex_1().min_h_0().child(self.view.clone()))
    }
}
