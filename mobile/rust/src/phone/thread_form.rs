//! Where a person's new thread of a project works, when the project's plugin on
//! its machine offers more than one place, or asks for settings, as the desktop's
//! dialogs ask it: which choice, then that choice's settings. The machine sets the
//! workspace up, through the connection the choices came through, then the chat
//! makes the thread there. Going back makes nothing.

use agent_chat_ui::project_threads::NewThreadRequest;
use agent_chat_ui::store::AppStore;
use code_code_chat::bindings::PersonThread;
use code_code_core::plugin::ThreadChoices;
use code_code_core::plugin::remote::RemoteProjectInfo;
use code_code_core::plugin::thread_workspace::CHOICE_FIELD;
use code_code_core::plugin::view::{Form, FormValues};
use code_code_remote_client::{Session, calls};
use gpui_kit::component::Disableable as _;
use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render, Task, TestSupportExt as _, WeakEntity, Window};

use super::form_fields::FormFields;
use super::{Ask, PhoneScreen, ui};
use crate::machine::Machine;
use crate::phone::colors::Palette;

/// A person's new thread of a project, waiting to be told where it works.
#[derive(Clone)]
pub struct NewThread {
    pub project: RemoteProjectInfo,
    /// The chat that makes it.
    pub store: WeakEntity<AppStore>,
    pub request: NewThreadRequest,
    /// What the project's plugin offers it, as the machine said through `seen`.
    pub choices: ThreadChoices,
    pub seen: Session,
}

impl std::fmt::Debug for NewThread {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewThread").field("project", &self.project.path).field("request", &self.request.request_id).finish_non_exhaustive()
    }
}

/// What the screen asks.
pub(super) enum Stage {
    /// Which of the choices the thread works in.
    Choosing,
    /// The settings of this choice.
    Settings(String),
}

/// What is asked first of where `choices` lets a new thread work: which choice,
/// when there are several; else the settings of the one there is, when it has
/// some; `None` when nothing is to be asked.
pub(super) fn first_question(choices: &ThreadChoices) -> Option<(Stage, Form)> {
    if let Some(chooser) = choices.chooser() {
        return Some((Stage::Choosing, chooser));
    }
    let form = choices.get(&choices.default)?.form.clone()?;
    Some((Stage::Settings(choices.default.clone()), Form { test: None, ..form }))
}

/// Have the machine of `thread` set up the workspace of its choice `choice` with
/// `values`, then its chat make it there.
pub(super) fn set_up(machine: &Entity<Machine>, thread: &NewThread, choice: String, values: FormValues, cx: &mut App) -> Task<anyhow::Result<()>> {
    let path = thread.project.path.clone();
    let configuring = machine.read(cx).change(&thread.seen, move |session| async move { session.call(calls::configure_thread(path, choice, values)).await });
    let (store, request) = (thread.store.clone(), thread.request.clone());
    cx.spawn(async move |cx| {
        let made = PersonThread::of(&configuring.await?);
        store.update(cx, |store, cx| store.start_configured(request, made.binding, made.pinned, cx))
    })
}

/// The screen asking where a new thread works.
pub(super) struct ThreadFormScreen {
    machine: Entity<Machine>,
    thread: NewThread,
    stage: Stage,
    fields: Entity<FormFields>,
    /// Why setting it up failed last.
    error: Option<String>,
    /// The workspace being set up.
    setting_up: Option<Task<()>>,
}

impl EventEmitter<Ask> for ThreadFormScreen {}

impl PhoneScreen for ThreadFormScreen {
    fn go_back(&mut self, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let _ = self.thread.store.update(cx, |store, cx| store.cancel_configuration(&self.thread.request, cx));
        cx.emit(Ask::ThreadSetupCancelled);
        true
    }
}

impl ThreadFormScreen {
    /// The screen asking `question` of where `thread`, of a project of `machine`,
    /// works, as [`first_question`] found it.
    pub(super) fn new(machine: Entity<Machine>, thread: NewThread, question: (Stage, Form), window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (stage, form) = question;
        let fields = cx.new(|cx| FormFields::new(form, window, cx));
        Self { machine, thread, stage, fields, error: None, setting_up: None }
    }

    /// Go on with what was filled in: from the choice to its settings, when it has
    /// some; else set the thread's workspace up.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.setting_up.is_some() {
            return;
        }
        let values = self.fields.read(cx).values(cx);
        let choice = match &self.stage {
            Stage::Choosing => values.get(CHOICE_FIELD).cloned().unwrap_or_default(),
            Stage::Settings(choice) => choice.clone(),
        };
        if let Stage::Choosing = self.stage
            && let Some(form) = self.thread.choices.get(&choice).and_then(|offered| offered.form.clone())
        {
            self.stage = Stage::Settings(choice);
            self.fields = cx.new(|cx| FormFields::new(Form { test: None, ..form }, window, cx));
            self.error = None;
            cx.notify();
            return;
        }
        let values = match self.stage {
            Stage::Choosing => FormValues::new(),
            Stage::Settings(_) => values,
        };
        let setting_up = set_up(&self.machine, &self.thread, choice, values, cx);
        self.error = None;
        self.setting_up = Some(cx.spawn(async move |this, cx| {
            let done = setting_up.await;
            let _ = this.update(cx, |this, cx| {
                this.setting_up = None;
                match done {
                    Ok(()) => cx.emit(Ask::ThreadConfigured),
                    Err(error) => {
                        this.error = Some(format!("{error:#}"));
                        cx.notify();
                    }
                }
            });
        }));
        cx.notify();
    }
}

impl Render for ThreadFormScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let form = self.fields.read(cx).form();
        let title = form.title.clone();
        let error = self.error.clone().map(|error| ui::note(error, p.danger, &p).id("thread-form-error").test_support());
        let submit = match self.setting_up {
            Some(_) => "Setting up…".to_owned(),
            None => form.submit.clone(),
        };
        let go = ui::main_button("thread-form-submit", submit).disabled(self.setting_up.is_some()).on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)));
        let body = ui::page().child(self.fields.clone()).children(error).child(ui::actions().child(go));
        ui::screen("thread-form", ui::header(Some(ui::back(cx)), title, None, &p), body)
    }
}
