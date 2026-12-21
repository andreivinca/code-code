//! Adding a project its plugin makes from a form rather than from files (a SQL server),
//! on this machine or on one added here: the menu entries of the plugins that do, and
//! the dialog that asks for the values. The same dialog edits such a project, and asks
//! where a person's new chat thread of a project works when its plugin offers a choice
//! or settings: which choice, then its settings, set up on the project's machine.

use std::future::ready;
use std::rc::Rc;

use agent_chat_ui::project_threads::NewThreadRequest;
use agent_chat_ui::store::AppStore;
use code_code_chat::bindings::{self, PersonThread};
use code_code_core::plugin::ThreadChoices;
use code_code_core::plugin::thread_workspace::CHOICE_FIELD;
use code_code_core::plugin::view::{Form, FormValues};
use code_code_core::state::ChatProject;
use gpui_kit::*;

use super::Shell;
use super::form_dialog::{FormDialog, FormEvent, FormTest};
use crate::ui::popup;

/// The dialog open, with the subscription that hears what it asks.
pub(super) struct OpenForm {
    purpose: Purpose,
    dialog: Entity<FormDialog>,
    _subscription: Subscription,
}

/// What the dialog's values are for.
enum Purpose {
    /// A new project of kind `kind` on `machine` (this one for `None`).
    Create { machine: Option<String>, kind: String },
    /// This project.
    Edit { generation: u64 },
    /// The choice a new thread works in ([`ThreadChoices::chooser`]).
    ThreadChoice(NewThread),
    /// The settings of choice `1` of a new thread.
    ThreadSettings(NewThread, String),
}

/// A person's new chat thread of a project, being chosen where it works.
#[derive(Clone)]
struct NewThread {
    generation: u64,
    /// The chat that makes it once it is set up.
    store: WeakEntity<AppStore>,
    request: NewThreadRequest,
    /// What its project's plugin offers, as it said when the person asked.
    choices: ThreadChoices,
}

impl NewThread {
    fn current(&self, cx: &App) -> Option<Entity<AppStore>> {
        self.store.upgrade().filter(|store| store.read(cx).configuring(&self.request))
    }
}

impl Shell {
    /// The kinds of project made from a form on `machine` (this one for `None`), with
    /// their forms.
    pub(crate) fn creation_forms(&self, machine: Option<&str>) -> Vec<(String, Form)> {
        self.ide.read().creation_forms(machine)
    }

    /// Open the dialog that adds a project of `kind` on `machine` (this one for `None`).
    pub(crate) fn open_creation_form(&mut self, machine: Option<String>, kind: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, form)) = self.creation_forms(machine.as_deref()).into_iter().find(|(form_kind, _)| *form_kind == kind) else {
            return;
        };
        let test = self.form_test(machine.clone(), kind.clone());
        self.open_form(form, test, Purpose::Create { machine, kind }, window, cx);
    }

    /// Open the dialog that edits the project at `ix`, filled in with what it was made
    /// from, once its machine gave the form; a toast says why when it cannot be.
    pub(crate) fn open_edit_form(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (asking, kind, generation) = {
            let ide = self.ide.read();
            let Some(project) = ide.projects().get(ix) else {
                return;
            };
            (ide.edit_form(ix), project.kind().to_string(), project.generation())
        };
        cx.spawn_in(window, async move |this, cx| {
            let form = asking.await;
            let _ = this.update_in(cx, |this, window, cx| match form {
                Ok(form) => {
                    let machine = {
                        let ide = this.ide.read();
                        let Ok(ix) = ide.project_by_generation(generation) else {
                            return;
                        };
                        ide.projects()[ix].machine()
                    };
                    let test = this.form_test(machine, kind);
                    this.open_form(form, test, Purpose::Edit { generation }, window, cx);
                }
                Err(error) => this.show_error("Cannot edit the project", &format!("{error:#}"), cx),
            });
        })
        .detach();
    }

    /// Ask where the new thread of `request` of the chat `store` of `project` works, as
    /// the project's plugin offers it now, on its machine: the chat makes it once the
    /// person chose and its settings are set up; nothing, when they cancel.
    pub(crate) fn configure_chat_thread(&mut self, project: ChatProject, store: WeakEntity<AppStore>, request: NewThreadRequest, window: &mut Window, cx: &mut Context<Self>) {
        let listing = self.ide.read().owner_index(&project).and_then(|ix| {
            let generation = self.ide.read().projects()[ix].generation();
            Ok((generation, bindings::thread_choices(&self.ide, ix)?))
        });
        cx.spawn_in(window, async move |this, cx| {
            let listed = match listing {
                Ok((generation, listing)) => listing.await.map(|choices| (generation, choices)),
                Err(error) => Err(error),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(chat) = store.upgrade() else {
                    return;
                };
                if !chat.read(cx).configuring(&request) {
                    return;
                }
                let listed = listed.and_then(|(generation, choices)| {
                    this.ide.read().project_by_generation(generation)?;
                    Ok((generation, choices))
                });
                let reason = match listed {
                    Ok((generation, Some(choices))) => {
                        this.choose_thread_workspace(NewThread { generation, store, request, choices }, window, cx);
                        return;
                    }
                    Ok((_, None)) => "code-code on the project's machine is too old to set up a thread's workspace: update it there".to_string(),
                    Err(error) => format!("{error:#}"),
                };
                chat.update(cx, |chat, cx| chat.cancel_configuration(&request, cx));
                this.show_error("Cannot start the thread", &reason, cx);
            });
        })
        .detach();
    }

    /// Ask which choice `thread` works in, unless there is one only.
    fn choose_thread_workspace(&mut self, thread: NewThread, window: &mut Window, cx: &mut Context<Self>) {
        match thread.choices.chooser() {
            Some(chooser) => self.open_form(chooser, no_test(), Purpose::ThreadChoice(thread), window, cx),
            None => {
                let choice = thread.choices.default.clone();
                self.choose_thread_settings(thread, choice, window, cx);
            }
        }
    }

    /// Ask for the settings of choice `choice` of `thread`, unless it has none.
    fn choose_thread_settings(&mut self, thread: NewThread, choice: String, window: &mut Window, cx: &mut Context<Self>) {
        match thread.choices.get(&choice).and_then(|offered| offered.form.clone()) {
            Some(form) => self.open_form(Form { test: None, ..form }, no_test(), Purpose::ThreadSettings(thread, choice), window, cx),
            None => self.set_up_thread(thread, choice, FormValues::new(), None, window, cx),
        }
    }

    /// Set up choice `choice` of `thread` with `values` on its project's machine, then
    /// have its chat make it and close `dialog`; `dialog` stays open saying why when
    /// that fails, else a toast does.
    fn set_up_thread(&mut self, thread: NewThread, choice: String, values: FormValues, dialog: Option<Entity<FormDialog>>, window: &mut Window, cx: &mut Context<Self>) {
        if thread.current(cx).is_none() {
            self.close_if_open(dialog.as_ref(), cx);
            return;
        }
        let configuring = self.ide.read().project_by_generation(thread.generation)
            .and_then(|ix| bindings::configure_thread(&self.ide, ix, choice, values));
        cx.spawn_in(window, async move |this, cx| {
            let configured = match configuring {
                Ok(configuring) => configuring.await,
                Err(error) => Err(error),
            };
            let _ = this.update_in(cx, |this, _, cx| {
                let Some(store) = thread.current(cx) else {
                    this.close_if_open(dialog.as_ref(), cx);
                    return;
                };
                let configured = configured.and_then(|prepared| {
                    this.ide.read().project_by_generation(thread.generation)?;
                    Ok(PersonThread::of(&prepared))
                });
                match configured {
                    Ok(made) => {
                        store.update(cx, |store, cx| store.start_configured(thread.request, made.binding, made.pinned, cx));
                        this.close_if_open(dialog.as_ref(), cx);
                    }
                    Err(error) => match &dialog {
                        Some(dialog) => dialog.update(cx, |dialog, cx| dialog.show_error(format!("{error:#}"), cx)),
                        None => {
                            store.update(cx, |store, cx| store.cancel_configuration(&thread.request, cx));
                            this.show_error("Cannot start the thread", &format!("{error:#}"), cx);
                        }
                    },
                }
            });
        })
        .detach();
    }

    /// What tries the values of a form of `kind`, on `machine` (this one for `None`).
    fn form_test(&self, machine: Option<String>, kind: String) -> FormTest {
        let ide = self.ide.clone();
        Rc::new(move |values: &FormValues| ide.read().test_form(machine.as_deref(), &kind, values))
    }

    /// Open the dialog of `form`, which `test` tries, its values for `purpose`.
    fn open_form(&mut self, form: Form, test: FormTest, purpose: Purpose, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = cx.new(|cx| FormDialog::new(form, test, window, cx));
        let subscription = cx.subscribe_in(&dialog, window, |this, dialog, event: &FormEvent, window, cx| match event {
            FormEvent::Submit(values) => this.submit_form(dialog, values, window, cx),
            FormEvent::Dismissed => this.close_form(cx),
        });
        dialog.update(cx, |dialog, cx| dialog.focus(window, cx));
        self.close_form(cx);
        self.form = Some(OpenForm { purpose, dialog, _subscription: subscription });
        cx.notify();
    }

    /// Add or change the project `dialog` describes, on its machine, and close the
    /// dialog once done; it stays open, saying why, when that fails.
    fn submit_form(&mut self, dialog: &Entity<FormDialog>, values: &FormValues, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.form else {
            return;
        };
        let done = match &open.purpose {
            Purpose::ThreadChoice(thread) => {
                let (thread, choice) = (thread.clone(), values.get(CHOICE_FIELD).cloned().unwrap_or_default());
                self.form = None;
                cx.notify();
                self.choose_thread_settings(thread, choice, window, cx);
                return;
            }
            Purpose::ThreadSettings(thread, choice) => {
                let (thread, choice) = (thread.clone(), choice.clone());
                self.set_up_thread(thread, choice, values.clone(), Some(dialog.clone()), window, cx);
                return;
            }
            Purpose::Create { machine, kind } => self.ide.update(|ide| ide.create_project(machine.as_deref(), kind, values)),
            Purpose::Edit { generation } => self.ide.update(|ide| match ide.project_by_generation(*generation) {
                Ok(ix) => ide.edit_project(ix, values),
                Err(error) => Box::pin(ready(Err(error))),
            }),
        };
        let dialog = dialog.clone();
        cx.spawn_in(window, async move |this, cx| {
            let done = done.await;
            let _ = this.update_in(cx, |this, window, cx| match done {
                Ok(()) => {
                    this.close_if_open(Some(&dialog), cx);
                    this.sync(window, cx);
                }
                Err(error) => dialog.update(cx, |dialog, cx| dialog.show_error(format!("{error:#}"), cx)),
            });
        })
        .detach();
    }

    /// An earlier submission may finish while another form is already open.
    fn close_if_open(&mut self, dialog: Option<&Entity<FormDialog>>, cx: &mut Context<Self>) {
        if self.form.as_ref().is_some_and(|open| Some(&open.dialog) == dialog) {
            self.close_form(cx);
        }
    }

    fn close_form(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.form.take() else {
            return;
        };
        if let Purpose::ThreadChoice(thread) | Purpose::ThreadSettings(thread, _) = open.purpose {
            let _ = thread.store.update(cx, |store, cx| store.cancel_configuration(&thread.request, cx));
        }
        cx.notify();
    }

    /// The open dialog, over the window; a click outside it closes it.
    pub(super) fn render_form(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let open = self.form.as_ref()?;
        let dismiss = cx.listener(|this, _, _, cx| this.close_form(cx));
        Some(popup::backdrop("form-backdrop", dismiss).flex().flex_col().items_center().pt(px(80.)).child(open.dialog.clone()))
    }
}

/// What tries the values of a form that has nothing to try.
fn no_test() -> FormTest {
    Rc::new(|_: &FormValues| Box::pin(ready(Err(anyhow::anyhow!("There is nothing to try")))))
}
