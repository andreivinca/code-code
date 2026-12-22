//! A project a plugin of a machine makes from a form rather than from files
//! (a SQL server), as the desktop's dialog adds one there: the plugin's
//! fields, a button that tries them from that machine when the plugin can,
//! and the one that adds the project there, its settings kept on that machine.

use code_code_core::plugin::remote::RemoteProjectInfo;
use code_code_core::plugin::view::Form;
use code_code_remote_client::{Session, calls};
use gpui_kit::component::Disableable as _;
use gpui_kit::{AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render, Task, TestSupportExt as _, Window};

use super::form_fields::FormFields;
use super::{Ask, PhoneScreen, ui};
use crate::machine::Machine;
use crate::phone::colors::Palette;

/// What the last try found, or why the last try or add failed.
struct Outcome {
    ok: bool,
    message: String,
}

/// The form of a kind of project of a machine.
pub(super) struct CreateScreen {
    machine: Entity<Machine>,
    kind: String,
    /// The connection the form came through, which adds the project.
    seen: Session,
    fields: Entity<FormFields>,
    outcome: Option<Outcome>,
    /// The try going on.
    testing: Option<Task<()>>,
    /// The project being added.
    adding: Option<Task<()>>,
}

impl EventEmitter<Ask> for CreateScreen {}

impl PhoneScreen for CreateScreen {}

impl CreateScreen {
    /// `form`, which makes projects of `kind` on `machine`, as `seen`, a
    /// connection to it, offered it.
    pub(super) fn new(machine: Entity<Machine>, seen: Session, kind: String, form: Form, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let fields = cx.new(|cx| FormFields::new(form, window, cx));
        Self { machine, kind, seen, fields, outcome: None, testing: None, adding: None }
    }

    /// Try the values typed from the machine, unless a try or an add is going on.
    fn test(&mut self, cx: &mut Context<Self>) {
        if self.testing.is_some() || self.adding.is_some() {
            return;
        }
        let (kind, values) = (self.kind.clone(), self.fields.read(cx).values(cx));
        let trying = self.machine.read(cx).with_session(move |session| async move { session.call(calls::test_form(kind, values)).await });
        self.outcome = None;
        self.testing = Some(cx.spawn(async move |this, cx| {
            let tried = trying.await;
            let _ = this.update(cx, |this, cx| {
                this.testing = None;
                this.outcome = Some(match tried {
                    Ok(message) => Outcome { ok: true, message },
                    Err(err) => Outcome { ok: false, message: format!("{err:#}") },
                });
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Add the project of the values typed there, through the connection the
    /// form came through; then show it, else say why it wasn't added.
    fn add(&mut self, cx: &mut Context<Self>) {
        if self.adding.is_some() {
            return;
        }
        let (kind, values) = (self.kind.clone(), self.fields.read(cx).values(cx));
        let adding = self.machine.read(cx).change(&self.seen, move |session| async move { session.call(calls::create_project(kind, values)).await });
        self.outcome = None;
        self.adding = Some(cx.spawn(async move |this, cx| {
            let added = adding.await;
            let _ = this.update(cx, |this, cx| this.added(added, cx));
        }));
        cx.notify();
    }

    fn added(&mut self, added: anyhow::Result<RemoteProjectInfo>, cx: &mut Context<Self>) {
        self.adding = None;
        match added {
            Ok(project) => cx.emit(Ask::Created { machine: self.machine.read(cx).profile().id.clone(), project }),
            Err(err) => {
                self.outcome = Some(Outcome { ok: false, message: format!("{err:#}") });
                cx.notify();
            }
        }
    }
}

impl Render for CreateScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let form = self.fields.read(cx).form();
        let title = form.title.clone();
        let outcome = self.outcome.as_ref().map(|outcome| {
            let (color, id) = match outcome.ok {
                true => (p.success, "form-tested"),
                false => (p.danger, "form-error"),
            };
            ui::note(outcome.message.clone(), color, &p).id(id).test_support()
        });
        let test = form.test.clone().map(|label| {
            let label = match self.testing {
                Some(_) => "Trying…".to_owned(),
                None => label,
            };
            ui::action("form-test", label, false, &p).disabled(self.testing.is_some() || self.adding.is_some()).on_click(cx.listener(|this, _, _, cx| this.test(cx)))
        });
        let submit = match self.adding {
            Some(_) => "Adding…".to_owned(),
            None => form.submit.clone(),
        };
        let add = ui::main_button("form-submit", submit).disabled(self.adding.is_some()).on_click(cx.listener(|this, _, _, cx| this.add(cx)));
        let body = ui::page().child(self.fields.clone()).children(outcome).child(ui::actions().children(test).child(add));
        ui::screen("create-form", ui::header(Some(ui::back(cx)), title, None, &p), body)
    }
}
