//! Asking where a person's new chat thread of a project works, when the project's plugin
//! offers a choice or settings: which choice, then its settings, set up on the project's
//! machine before the chat makes the thread.

use std::future::ready;
use std::rc::Rc;

use agent_chat_ui::project_threads::NewThreadRequest;
use agent_chat_ui::store::AppStore;
use code_code_chat::bindings::{self, PersonThread};
use code_code_core::ide::ProjectRef;
use code_code_core::plugin::ThreadChoices;
use code_code_core::plugin::view::{Form, FormValues};
use gpui_kit::*;

use super::Purpose;
use super::dialog::{FormDialog, FormTest};
use crate::shell::Shell;

/// A person's new chat thread of a project, being chosen where it works.
#[derive(Clone)]
pub(super) struct NewThread {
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

    /// Tell the chat that the person gave the thread up.
    pub(super) fn cancel(&self, cx: &mut App) {
        let _ = self.store.update(cx, |store, cx| store.cancel_configuration(&self.request, cx));
    }
}

impl Shell {
    /// Ask where the new thread of `request` of the chat `store` of `project` works, as
    /// the project's plugin offers it now, on its machine: the chat makes it once the
    /// person chose and its settings are set up; nothing, when they cancel.
    pub(in crate::shell) fn configure_chat_thread(&mut self, project: ProjectRef, store: WeakEntity<AppStore>, request: NewThreadRequest, window: &mut Window, cx: &mut Context<Self>) {
        let listing = self.ide.read().index_of(&project).and_then(|ix| {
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
                match listed {
                    Ok((generation, choices)) => this.choose_thread_workspace(NewThread { generation, store, request, choices }, window, cx),
                    Err(error) => {
                        chat.update(cx, |chat, cx| chat.cancel_configuration(&request, cx));
                        this.show_error("Cannot start the thread", &format!("{error:#}"), cx);
                    }
                }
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
    pub(super) fn choose_thread_settings(&mut self, thread: NewThread, choice: String, window: &mut Window, cx: &mut Context<Self>) {
        match thread.choices.get(&choice).and_then(|offered| offered.form.clone()) {
            Some(form) => self.open_form(Form { test: None, ..form }, no_test(), Purpose::ThreadSettings(thread, choice), window, cx),
            None => self.set_up_thread(thread, choice, FormValues::new(), None, window, cx),
        }
    }

    /// Set up choice `choice` of `thread` with `values` on its project's machine, then
    /// have its chat make it and close `dialog`; `dialog` stays open saying why when
    /// that fails, else a toast does.
    pub(super) fn set_up_thread(&mut self, thread: NewThread, choice: String, values: FormValues, dialog: Option<Entity<FormDialog>>, window: &mut Window, cx: &mut Context<Self>) {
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
}

/// What tries the values of a form that has nothing to try.
fn no_test() -> FormTest {
    Rc::new(|_: &FormValues| Box::pin(ready(Err(anyhow::anyhow!("There is nothing to try")))))
}
