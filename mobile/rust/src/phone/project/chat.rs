//! The chat of a project's screen: made on the thread it showed last, and what it asks
//! of the phone while it is open.

use std::path::Path;
use std::rc::Rc;

use agent_chat_ui::active::LeadOf;
use agent_chat_ui::chat::{ChatView, started_by};
use agent_chat_ui::panel::agent::AgentView;
use agent_chat_ui::project_threads::{ChatScope, CreationState, NewThreadRequest};
use agent_chat_ui::renaming::ThreadRename;
use agent_chat_ui::store::{AppStore, ChatDefaults, HostActions, StoreEvent};
use agent_chat_ui::windows::{self, AppEnv};
use code_code_core::plugin::remote::RemoteProjectInfo;
use code_code_core::plugin::view::FormValues;
use code_code_core::{artifacts, paths};
use code_code_remote_client::calls;
use code_code_touch_kit::with_rem_size;
use gpui_kit::assets::IconName;
use gpui_kit::{AppContext as _, Context, Entity, IntoElement as _, Subscription, Window, px};
use gpui_kit_material::tokens::typography::BASE_PX;
use loft_protocol::{HarnessId, ThreadId, ThreadStatus};

use super::branches::ProjectBranches;
use super::{Page, ProjectScreen};
use crate::chats::{ChatKey, KeptActiveThreads, SharedChats};
use crate::machine::Machine;
use crate::phone::agents::MachineChat;
use crate::phone::closing::ChatCloser;
use crate::phone::colors::Palette;
use crate::phone::project_picker::Draft;
use crate::phone::thread_form::{self, NewThread};
use crate::phone::{Ask, ui};
use crate::profiles::Place;
use crate::{page_server, tools};

/// The chat of a project or of the Lead, once it showed.
pub(super) struct Chat {
    pub view: Entity<ChatView>,
    /// Its client of the machine's host, which keeps its threads.
    pub store: Entity<AppStore>,
    /// Keeps the thread the chat shows whenever it changes.
    _shown: Subscription,
    opening: Option<Subscription>,
}

impl ProjectScreen {
    /// A drawer selection can target a project that is already showing another
    /// thread or one of its tools. Keep its chat and pending drafts alive.
    pub(in crate::phone) fn open_thread(&mut self, thread: ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        self.show(Page::Chat, window, cx);
        let Some(chat) = &mut self.chat else {
            return;
        };
        chat.opening = None;
        if !chat.store.read(cx).selection_loading(&thread) {
            chat.view.update(cx, |view, cx| view.open_listed(thread, cx));
            return;
        }
        // Open after the initial snapshot so its saved close cannot cancel the tap.
        chat.opening = Some(cx.observe(&chat.store, move |screen, store, cx| {
            if store.read(cx).selection_loading(&thread) {
                return;
            }
            let Some(chat) = &mut screen.chat else {
                return;
            };
            chat.opening = None;
            if store.read(cx).listed_threads().any(|entry| entry.id == thread) {
                chat.view.update(cx, |view, cx| view.open_listed(thread.clone(), cx));
            }
        }));
    }

    /// Close the thread the chat shows when it is a new one with nothing in it, for the
    /// list of threads.
    pub(in crate::phone) fn leave_unused_thread(&self, cx: &mut Context<Self>) {
        let Some(chat) = &self.chat else {
            return;
        };
        chat.view.update(cx, |view, cx| {
            if view.shows_unused(cx) {
                view.show_threads(cx);
            }
        });
    }

    /// The chat, made the first time: on the thread it showed last, as the
    /// kept chats say, keeping the thread it shows from then on.
    pub(super) fn open_chat(&mut self, draft: Option<Draft>, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat.is_some() {
            return;
        }
        // Keep the draft's agent as the fallback when the new host has no default.
        let harness = draft.as_ref().map(|draft| draft.agent.clone()).unwrap_or_else(|| HarnessId(HarnessId::CLAUDE.to_owned()));
        let defaults = ChatDefaults { dir: self.key.dir.clone(), harness };
        let (store, view) = chat(&self.machine, defaults, self.key.scope.clone(), window, cx);
        let closer = ChatCloser::new(self.machine.downgrade(), self.project.as_ref().map(|project| project.path.clone()));
        store.update(cx, |store, _| {
            store.set_active_threads(Rc::new(KeptActiveThreads::new(self.chats.clone(), self.key.clone())));
            store.set_thread_closer(Rc::new(closer));
        });
        if let Some(project) = &self.project {
            store.update(cx, |store, cx| store.set_host_actions(HostActions { pages: true, ..HostActions::default() }, cx));
            let branches = ProjectBranches::new(self.machine.downgrade(), project.path.clone());
            store.update(cx, |store, _| store.set_thread_branches(Rc::new(branches)));
            propose_new_threads(&self.machine, project, &store, cx);
        }
        if let Some(draft) = draft {
            view.update(cx, |view, cx| view.start_new_from(draft.view, draft.thread, cx));
        } else {
            let last = self.chats.borrow().shown(&self.key);
            if let Some(thread) = last {
                view.update(cx, |view, cx| view.open_listed(thread, cx));
            }
        }
        let shown = remember_shown(&view, self.chats.clone(), self.key.clone(), window, cx);
        cx.subscribe_in(&store, window, Self::follow).detach();
        store.update(cx, |store, cx| store.set_git(self.git.clone(), cx));
        self.chat = Some(Chat { view, store, _shown: shown, opening: None });
        self.title_chat(cx);
        self.follow_thread(window, cx);
    }

    /// Title the chat, once it is made, by its project, or by the machine whose Lead it is, in
    /// the looks of that one's.
    pub(super) fn title_chat(&self, cx: &mut Context<Self>) {
        let Some(chat) = &self.chat else {
            return;
        };
        let (title, lead) = match &self.project {
            Some(project) => (project.name.clone(), None),
            None => {
                let machine = self.machine.read(cx);
                (machine.name().to_owned(), Some(LeadOf::of(machine.is_test_machine() == Some(true))))
            }
        };
        chat.view.update(cx, |view, cx| {
            view.set_title(title, lead);
            cx.notify();
        });
    }

    /// Do what the chat's `event` asks of the phone: show a file of the
    /// machine, a turn's changes, the project's, another of its pages, a
    /// subagent, a thread of another project, an artifact, or a link the user tapped; or ask
    /// for a thread's new title.
    fn follow(&mut self, store: &Entity<AppStore>, event: &StoreEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            StoreEvent::OpenFile { thread_id, rel_path } | StoreEvent::OpenTurnDiff { thread_id, path: Some(rel_path), .. } => {
                let Some(cwd) = store.read(cx).thread_cwd(thread_id, cx) else {
                    return;
                };
                let target = self.target();
                if self.project.is_some() && target.is_none() {
                    let why = self.route.notice().map(|(title, reason)| format!("{title}. {reason}")).unwrap_or_default();
                    store.update(cx, |store, cx| store.toast_error(format!("Could not open the file: {why}"), cx));
                    return;
                }
                let machine = self.machine.read(cx).id().to_owned();
                cx.emit(Ask::File { machine, target, path: paths::spelled_join(&cwd, rel_path) });
            }
            StoreEvent::OpenTurnDiff { turn_id, path: None, .. } if self.project.is_some() => {
                self.show(Page::Changes, window, cx);
                if let Some(changes) = self.tools.changes.clone().filter(|_| self.page == Page::Changes) {
                    changes.update(cx, |changes, cx| changes.select_turn(turn_id, cx));
                }
            }
            StoreEvent::ShowChanges { .. } if self.project.is_some() => self.show(Page::Changes, window, cx),
            StoreEvent::ShowPage { page, .. } if self.project.is_some() => self.show(Page::of(*page), window, cx),
            StoreEvent::OpenAgent { thread_id, item_id } => {
                let subagent = cx.new(|cx| AgentView::new(store.clone(), thread_id.clone(), item_id.clone(), cx));
                cx.emit(Ask::Subagent(subagent));
            }
            StoreEvent::OpenThread { thread_id, project_path } => {
                let machine = self.machine.read(cx);
                let project = machine.connection().projects().iter().find(|project| project.path == Path::new(project_path)).cloned();
                match project {
                    Some(project) => cx.emit(Ask::Thread { place: Place::Project { machine: machine.id().to_owned(), project }, thread: thread_id.clone() }),
                    None => store.update(cx, |store, cx| store.toast_error(format!("Open the thread's project first: {project_path}"), cx)),
                }
            }
            StoreEvent::OpenArtifact { thread_id, title } => self.open_artifact(store, thread_id.to_string(), title, cx),
            StoreEvent::RenameThread { thread_id } => ThreadRename::new(store.clone(), thread_id.clone()).ask(window, cx),
            StoreEvent::ConfigureThread { request } => self.configure_thread(store, request.clone(), cx),
            StoreEvent::Browse { url } => cx.open_url(url),
            _ => {}
        }
    }

    /// Ask where the new thread of `request` of the chat of `store` works, as the
    /// project's plugin offers it now on its machine: the chat makes it once the
    /// person chose and its settings are set up, at once when nothing is to be
    /// asked; nothing when they go back. Why it can't be, in the chat.
    fn configure_thread(&mut self, store: &Entity<AppStore>, request: NewThreadRequest, cx: &mut Context<Self>) {
        let (Some(project), Some(seen)) = (self.project.clone(), self.machine.read(cx).session()) else {
            store.update(cx, |store, cx| store.cancel_configuration(&request, cx));
            return;
        };
        let path = project.path.clone();
        let listing = self.machine.read(cx).change(&seen, move |session| async move { session.call(calls::thread_choices(path)).await });
        let (machine, store) = (self.machine.clone(), store.downgrade());
        cx.spawn(async move |screen, cx| {
            let listed = listing.await;
            if !store.read_with(cx, |store, _| store.configuring(&request)).unwrap_or(false) {
                return;
            }
            let failed = |error: String, cx: &mut gpui_kit::AsyncApp| {
                let _ = store.update(cx, |store, cx| {
                    if store.configuring(&request) {
                        store.cancel_configuration(&request, cx);
                        store.toast_error(format!("Cannot start the thread: {error}"), cx);
                    }
                });
            };
            let choices = match listed {
                Ok(choices) => choices,
                Err(error) => return failed(format!("{error:#}"), cx),
            };
            let thread = NewThread { project, store: store.clone(), request: request.clone(), choices, seen };
            if thread_form::first_question(&thread.choices).is_some() {
                let _ = screen.update(cx, |screen, cx| cx.emit(Ask::NewThread { machine: screen.machine.read(cx).id().to_owned(), thread }));
                return;
            }
            let choice = thread.choices.default.clone();
            let setting_up = cx.update(|cx| thread_form::set_up(&machine, &thread, choice, FormValues::new(), cx));
            if let Err(error) = setting_up.await {
                failed(format!("{error:#}"), cx);
            }
        })
        .detach();
    }

    /// Read the page of the artifact titled `title` that `thread` published,
    /// and open it in the browser, served from this device; why it couldn't
    /// be, in the chat of `store`.
    fn open_artifact(&mut self, store: &Entity<AppStore>, thread: String, title: &str, cx: &mut Context<Self>) {
        let name = match artifacts::name_of(title) {
            Ok(name) => name,
            Err(err) => {
                store.update(cx, |store, cx| store.toast_error(format!("Could not open the artifact: {err:#}"), cx));
                return;
            }
        };
        let key = format!("{thread}/{name}");
        let reading = self.machine.read(cx).with_session(move |session| tools::artifact_page(session, thread, name));
        let store = store.downgrade();
        self.opening = Some(cx.spawn(async move |_, cx| {
            let read = reading.await;
            cx.update(|cx| match read.and_then(|html| page_server::serve(&key, html, cx)) {
                Ok(url) => cx.open_url(&url),
                Err(err) => {
                    let _ = store.update(cx, |store, cx| store.toast_error(format!("Could not open the artifact: {err:#}"), cx));
                }
            });
        }));
    }
}

/// Have the user's new threads in the chat of `store` made in the workspace the
/// plugin of `project` proposes on `machine`, once it says; refused, saying why,
/// when it can't.
fn propose_new_threads(machine: &Entity<Machine>, project: &RemoteProjectInfo, store: &Entity<AppStore>, cx: &mut Context<ProjectScreen>) {
    let path = project.path.clone();
    let proposing = machine.read(cx).with_session(move |session| async move { Ok(tools::new_thread(session, path).await) });
    let store = store.downgrade();
    cx.spawn(async move |_, cx| {
        let new = match proposing.await {
            Ok(new) => new,
            Err(error) => CreationState::Refused(format!("{error:#}")),
        };
        let _ = store.update(cx, |store, cx| store.set_creation(new, cx));
    })
    .detach();
}

/// The chat `scope` of folder `dir` of `machine`, starting on its list of
/// threads, with a way back in its header, or up to the thread whose agent started the
/// one shown: its store and its view.
fn chat(machine: &Entity<Machine>, defaults: ChatDefaults, scope: ChatScope, window: &mut Window, cx: &mut Context<ProjectScreen>) -> (Entity<AppStore>, Entity<ChatView>) {
    let runtime = cx.global::<AppEnv>().runtime.clone();
    let place = machine.read(cx).place();
    let store = cx.new(|cx| AppStore::new(runtime, place, defaults, scope, cx));
    let chat = cx.new(|cx| ChatView::new(store.clone(), window, cx));
    windows::embed(window.window_handle(), &store, cx);
    let screen = cx.entity().downgrade();
    let (machine, threads) = (machine.clone(), store.clone());
    chat.update(cx, |chat, _| {
        chat.set_header_start(move |shown, chat, cx| {
            let screen = screen.clone();
            let p = Palette { elevated: chat.background, ..Palette::of(cx) };
            let parent = shown.and_then(|shown| parent_of(shown, machine.read(cx), threads.read(cx)));
            let (button, ask) = match parent {
                Some(parent) => (ui::header_button("chat-parent", IconName::CornerLeftUp, "Parent thread", &p), parent),
                None => (ui::header_button("chat-back", IconName::ArrowLeft, "Back", &p), Ask::Back),
            };
            let button = button.on_click(move |_, _, cx| {
                let _ = screen.update(cx, |_, cx| cx.emit(ask.clone()));
            });
            with_rem_size(px(BASE_PX), button).into_any_element()
        });
    });
    (store, chat)
}

/// What shows the thread whose agent started `thread`, in the chat of `machine` that lists
/// it, as the host of `store` has them; `None` for a thread no other one started, or whose
/// parent is gone.
fn parent_of(thread: &ThreadId, machine: &Machine, store: &AppStore) -> Option<Ask> {
    let parent = started_by(store.workspace.thread(thread)?)?;
    let (parent, chat) = MachineChat::of_id(machine, store, parent)?;
    (parent.status != ThreadStatus::Archived).then(|| Ask::Thread { place: chat.place, thread: parent.id.clone() })
}

/// Keep in `chats` the thread `chat`, the one of `key`, shows, each time it changes,
/// and have the pages follow it to the workspace it works in.
fn remember_shown(chat: &Entity<ChatView>, chats: SharedChats, key: ChatKey, window: &mut Window, cx: &mut Context<ProjectScreen>) -> Subscription {
    let mut remembered = chat.read(cx).shown_thread(cx);
    cx.observe_in(chat, window, move |screen, chat, window, cx| {
        screen.follow_thread(window, cx);
        let shown = chat.read(cx).shown_thread(cx);
        if shown != remembered {
            if let Err(err) = chats.borrow_mut().set_shown(&key, shown.clone()) {
                tracing::warn!("couldn't keep the thread the chat of {} shows: {err:#}", key.dir);
            }
            remembered = shown;
            cx.notify();
        }
    })
}
