//! Which workspace a project shows with the thread its chat shows, and asking where a new
//! thread works. The rules are the desktop's (`code-code-gui`'s `shell/chats/selection.rs`):
//! each time the chat shows another thread, or the one it shows moves, the workspace of that
//! thread is found, a notice in place of the editors meanwhile, and only the newest request
//! shows.

use std::rc::Rc;

use agent_chat_model::scope::NewThreadRequest;
use agent_chat_tui::Store;
use code_code_chat::bindings::{self, PersonThread};
use code_code_chat::shown::ShownThread;
use code_code_core::Ide;
use code_code_core::ide::{ProjectRef, ResolvedWorkspace};
use code_code_core::plugin::ThreadChoices;
use code_code_core::plugin::view::{self, FormValues};
use loft_protocol::{ThreadId, WorkIn};

use super::{Action, App};
use crate::chats::{ChatOf, Notice, shown_thread};
use crate::overlays::{Form, Overlay, Palette};

/// A request of a project's chat to show the workspace of the thread it shows.
struct Ticket {
    /// Which request it is: one found after a newer one was made is not shown.
    generation: u64,
    owner: ProjectRef,
    thread: ThreadId,
    /// Where the thread worked then, as the chat knew it.
    shown: ShownThread,
}

/// A person's new thread of a project, being chosen where it works.
#[derive(Clone)]
struct NewThread {
    of: ChatOf,
    /// The project's, as it was when the person asked.
    generation: u64,
    request: NewThreadRequest,
}

impl App {
    /// Show the project shown with the thread it showed last, as the last session left it.
    pub(super) fn restore_thread(&mut self) {
        let saved = {
            let ide = self.ide.read();
            ide.active().and_then(|ix| Some((ix, ide.saved_thread_selection(ix)?)))
        };
        if let Some((ix, thread)) = saved {
            self.chats.restore(ix, thread);
        }
    }

    /// Show `project`, the one shown, with the workspace `thread` of its chat works in.
    pub(super) fn show_thread_workspace(&mut self, project: ProjectRef, thread: ThreadId) {
        let of = ChatOf::Project(project.clone());
        let is_shown = self.ide.read().active().is_some_and(|ix| self.ide.read().projects()[ix].reference() == project);
        let shown = self.chats.chat(&of).filter(|chat| is_shown && chat.store.requested_thread() == Some(&thread)).map(|chat| shown_thread(&chat.store, &thread));
        let Some(shown) = shown else {
            return;
        };
        let generation = self.ide.update(Ide::begin_selection);
        let notice = match &shown {
            ShownThread::Missing => unavailable(&project, &thread, "This thread is no longer listed for this project."),
            ShownThread::Pending(binding) => {
                let observed = self.ide.update(|ide| ide.observe_binding(&project, binding));
                match observed {
                    Ok(_) => held_back(&project, &thread, &shown),
                    Err(error) => unavailable(&project, &thread, &format!("{error:#}")),
                }
            }
            ShownThread::Bound(binding) if binding.checkout.is_none() && self.ide.read().presents(&project, &binding.thread, binding.revision) => {
                self.chats.notice = None;
                return;
            }
            ShownThread::Bound(binding) => opening(&project, binding.label.clone().unwrap_or_else(|| binding.cwd.display().to_string())),
            ShownThread::Original | ShownThread::Loading => opening(&project, String::new()),
        };
        self.chats.notice = Some((project.clone(), notice));
        let Some(request) = shown.request(project.clone()) else {
            return;
        };
        let ticket = Ticket { generation, owner: project, thread, shown };
        let ide = self.ide.clone();
        let resolving = async move { Ide::resolve_workspace(&ide, request).await };
        self.after(resolving, move |app, resolved| app.show_found_workspace(ticket, resolved));
    }

    /// Show the workspace found for `ticket`, if the thread, where it works and what the
    /// window shows are still as they were.
    fn show_found_workspace(&mut self, ticket: Ticket, found: anyhow::Result<ResolvedWorkspace>) {
        let Ticket { generation, owner, thread, shown } = ticket;
        let is_asked = |store: &Store| store.requested_thread() == Some(&thread) && shown_thread(store, &thread) == shown;
        let is_newest = self.ide.read().selection_generation() == generation;
        if !is_newest || !self.chats.chat(&ChatOf::Project(owner.clone())).is_some_and(|chat| is_asked(&chat.store)) {
            return;
        }
        let committed = found.and_then(|found| self.ide.update(|ide| ide.commit_selection(generation, &found)));
        self.chats.notice = committed.err().map(|error| (owner.clone(), unavailable(&owner, &thread, &format!("{error:#}"))));
        self.sync();
    }

    /// The notice in place of the editors of the project shown, if one shows.
    pub(super) fn notice(&self) -> Option<Notice> {
        let (owner, notice) = self.chats.notice.as_ref()?;
        let ide = self.ide.read();
        let shown = ide.active().map(|ix| ide.projects()[ix].reference());
        (shown.as_ref() == Some(owner)).then(|| notice.clone())
    }

    /// Leave the thread's workspace for the project's own, without its chat.
    fn show_original(&mut self, project: &ProjectRef) {
        let shown = self.ide.update(|ide| ide.index_of(project).and_then(|ix| ide.show_original(ix)));
        if let Err(error) = shown {
            return self.tell("Could not open the project", format!("{error:#}"));
        }
        self.show_chat(None);
    }

    // Where a new thread works.

    /// Ask where the new thread of `request` of the chat of `project` works, as the
    /// project's plugin offers it now, on its machine.
    pub(super) fn configure_thread(&mut self, project: ProjectRef, request: NewThreadRequest) {
        let listing = self.ide.read().index_of(&project).and_then(|ix| {
            let generation = self.ide.read().projects()[ix].generation();
            Ok((generation, bindings::thread_choices(&self.ide, ix)?))
        });
        let of = ChatOf::Project(project);
        let (generation, listing) = match listing {
            Ok(listing) => listing,
            Err(error) => return self.give_up_thread(&of, &request, Some(error)),
        };
        let thread = NewThread { of, generation, request };
        self.after(listing, move |app, choices| match choices {
            Ok(choices) => app.offer_choices(thread, choices),
            Err(error) => app.give_up_thread(&thread.of, &thread.request, Some(error)),
        });
    }

    fn offer_choices(&mut self, thread: NewThread, choices: ThreadChoices) {
        if !self.is_configuring(&thread) {
            return;
        }
        if choices.chooser().is_none() {
            let form = choices.get(&choices.default).and_then(|choice| choice.form.clone());
            return self.choose_thread_settings(thread, choices.default, form);
        }
        let rows = choices.choices.into_iter().map(|choice| {
            let detail = choice.unavailable.clone().unwrap_or(choice.description);
            let (thread, id, form) = (thread.clone(), choice.id, choice.form);
            let action = match choice.unavailable {
                Some(_) => Action::Nothing,
                None => Action::Do(Rc::new(move |app| app.choose_thread_settings(thread.clone(), id.clone(), form.clone()))),
            };
            (choice.label, detail, action)
        });
        let palette = Palette::choices("New thread: where does it work?", rows.collect());
        let given_up = Action::Do(Rc::new(move |app| app.give_up_thread(&thread.of, &thread.request, None)));
        self.open_palette(palette.or_else(given_up));
    }

    fn is_configuring(&mut self, thread: &NewThread) -> bool {
        self.chats.chat(&thread.of).is_some_and(|chat| chat.store.configuring(&thread.request))
    }

    /// Ask for the settings of choice `choice` of `thread` with its `form`, unless it has none.
    fn choose_thread_settings(&mut self, thread: NewThread, choice: String, form: Option<view::Form>) {
        let Some(form) = form else {
            return self.set_up_thread(thread, choice, FormValues::new(), None);
        };
        let given_up = {
            let thread = thread.clone();
            Action::Do(Rc::new(move |app: &mut App| app.give_up_thread(&thread.of, &thread.request, None)))
        };
        let form = Form::new(form, move |app, values, serial| app.set_up_thread(thread.clone(), choice.clone(), values, Some(serial)));
        self.set_overlay(Some(Overlay::Form(Box::new(form.or_else(given_up)))));
    }

    /// Set up choice `choice` of `thread` with `values` on its project's machine, then have
    /// its chat make it, closing the form numbered `form` the values are from.
    fn set_up_thread(&mut self, thread: NewThread, choice: String, values: FormValues, form: Option<u64>) {
        let ix = self.ide.read().project_by_generation(thread.generation);
        let configuring = match ix.and_then(|ix| bindings::configure_thread(&self.ide, ix, choice, values)) {
            Ok(configuring) => configuring,
            Err(error) => return self.fail_thread(&thread, form, error),
        };
        self.after(configuring, move |app, configured| {
            if !app.is_configuring(&thread) {
                return;
            }
            let made = configured.and_then(|prepared| {
                app.ide.read().project_by_generation(thread.generation)?;
                Ok(PersonThread::of(&prepared))
            });
            match made {
                Ok(made) => {
                    if let Some(chat) = app.chats.chat(&thread.of) {
                        chat.store.start_configured(thread.request, made.binding, made.pinned);
                    }
                    if let Some(form) = form {
                        app.finish_form(form, Ok(()));
                    }
                }
                Err(error) => app.fail_thread(&thread, form, error),
            }
        });
    }

    /// Say why `thread` could not be set up: in the form numbered `form` its settings are
    /// from, which stays open to change them, or else giving the thread up.
    fn fail_thread(&mut self, thread: &NewThread, form: Option<u64>, error: anyhow::Error) {
        match form {
            Some(form) => self.finish_form(form, Err(error)),
            None => self.give_up_thread(&thread.of, &thread.request, Some(error)),
        }
    }

    /// Tell the chat of `of` that the thread of `request` is not made, and the user why,
    /// unless they gave it up themselves.
    fn give_up_thread(&mut self, of: &ChatOf, request: &NewThreadRequest, error: Option<anyhow::Error>) {
        if let Some(chat) = self.chats.chat(of) {
            chat.store.cancel_configuration(request);
        }
        if let Some(error) = error {
            self.tell("Cannot start the thread", format!("{error:#}"));
        }
    }
}

/// What shows while the workspace of a thread of `project`, called `detail`, is found.
fn opening(project: &ProjectRef, detail: String) -> Notice {
    Notice { title: "Opening this thread's workspace".into(), detail, actions: vec![open_original(project)] }
}

/// What shows while the workspace of `thread` of `project`, which works where `shown` says,
/// cannot show.
fn held_back(project: &ProjectRef, thread: &ThreadId, shown: &ShownThread) -> Notice {
    let (title, detail) = shown.held_back().unwrap_or_default();
    let mut actions = Vec::new();
    if shown.waits_for_worktree() {
        actions.push(("Open IDE", in_store(project, thread, |store, thread| store.prepare_thread_workspace(thread))));
        actions.push(("Work in the Project Instead", in_store(project, thread, |store, thread| store.set_thread_workspace(thread, WorkIn::Local))));
    }
    actions.push(open_original(project));
    Notice { title, detail, actions }
}

/// What shows when the workspace of `thread` of `project` could not be shown, for `why`.
fn unavailable(project: &ProjectRef, thread: &ThreadId, why: &str) -> Notice {
    let (owner, id) = (project.clone(), thread.clone());
    let retry = Action::Do(Rc::new(move |app| app.show_thread_workspace(owner.clone(), id.clone())));
    Notice { title: "This thread's workspace cannot be opened".into(), detail: why.into(), actions: vec![("Retry", retry), open_original(project)] }
}

fn open_original(project: &ProjectRef) -> (&'static str, Action) {
    let project = project.clone();
    ("Open Original", Action::Do(Rc::new(move |app| app.show_original(&project))))
}

/// Has the chat of `project` do `run` with `thread`.
fn in_store(project: &ProjectRef, thread: &ThreadId, run: fn(&mut Store, ThreadId)) -> Action {
    let (of, thread) = (ChatOf::Project(project.clone()), thread.clone());
    Action::Do(Rc::new(move |app| {
        if let Some(chat) = app.chats.chat(&of) {
            run(&mut chat.store, thread.clone());
        }
    }))
}
