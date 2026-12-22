//! A project opens on its list of threads. A thread has Artifacts in its
//! header and project icons below its composer. Explorer, Changes and
//! Run use the thread's workspace. The machine's Lead has only its chat.

mod branches;
mod changes;
mod explorer;
mod route;
mod run;

use std::time::Duration;
use std::rc::Rc;

use agent_chat_ui::chat::ChatView;
use agent_chat_ui::panel::agent::AgentView;
use agent_chat_ui::project_threads::{ChatScope, CreationState, NewThreadRequest};
use agent_chat_ui::store::{AppStore, ChatDefaults, HostActions, ProjectGit, ProjectPage, StoreEvent};
use agent_chat_ui::windows::{self, AppEnv};
use code_code_core::{artifacts, paths};
use code_code_core::kept_chats::ChatOwner;
use code_code_core::plugin::remote::RemoteProjectInfo;
use code_code_core::plugin::view::FormValues;
use code_code_touch_kit::with_rem_size;
use gpui_kit::assets::IconName;
use gpui_kit::base::{Tab, Tabs};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{AnyElement, AppContext as _, Context, ElementId, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, StatefulInteractiveElement as _, Styled as _, Subscription, Task, TestSupportExt as _, Window, div, px, svg};
use gpui_kit_material::components::{Badge, Ripple, TOOLBAR_MARGIN, TOOLBAR_SIZE, Toolbar};
use gpui_kit_material::motion::page_enter;
use gpui_kit_material::tokens::typography::BASE_PX;
use loft_protocol::HarnessId;

use super::thread_form::{self, NewThread};
use super::project_picker::Draft;
use super::{Ask, PhoneScreen, ui};
use crate::chats::{KeptActiveThreads, SharedChats};
use crate::machine::Machine;
use crate::phone::colors::Palette;
use crate::tools::Target;
use crate::{pages, tools};

use self::branches::ProjectBranches;
use self::changes::ChangesView;
use self::explorer::ExplorerView;
use self::route::Route;
use self::run::RunView;

/// The size of a rem in the chat, which measures its text, buttons and icons
/// in rems: a fifth larger than the window's, for reading on a phone.
pub(super) const CHAT_REM_SIZE: Pixels = px(19.);

/// How often the seen screen reads how many files the project has changed.
const COUNT_POLL: Duration = Duration::from_secs(5);

/// The most a badge counts; above it, it says "99+".
const MOST_COUNTED: u32 = 99;

/// A page of a project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Chat,
    Explorer,
    Changes,
    Run,
}

const TOOLBAR_ITEMS: [(Page, &str, &str, IconName); 4] = [
    (Page::Explorer, "explorer", "Explorer", IconName::FolderTree),
    (Page::Changes, "changes", "Changes", IconName::GitCompare),
    (Page::Run, "run", "Run", IconName::Play),
    (Page::Chat, "chat", "Chat", IconName::MessageSquare),
];

impl Page {
    /// The composer may keep focus after Android dismisses the keyboard.
    /// Use the IME inset so the toolbar returns as soon as the keyboard closes.
    fn shows_toolbar(self, thread_open: bool, keyboard_height: Pixels) -> bool {
        self != Page::Chat || (thread_open && keyboard_height <= Pixels::ZERO)
    }

    /// The page that shows `page` of a project.
    fn of(page: ProjectPage) -> Self {
        match page {
            ProjectPage::Explorer | ProjectPage::Search => Page::Explorer,
            ProjectPage::Run => Page::Run,
        }
    }
}

/// The screen of a project's pages, or of the Lead's chat. Each page is
/// made the first time it shows, and kept, as it was left, while the screen is.
pub struct ProjectScreen {
    machine: Entity<Machine>,
    /// The folder the chat's agents work in.
    dir: String,
    /// Where the chat's threads are kept.
    chats: SharedChats,
    /// The project; `None` for the Lead, which has only its chat.
    project: Option<RemoteProjectInfo>,
    /// Where the pages act: the workspace of the thread the chat showed last, as
    /// of where it was heard to work, else the project's own.
    route: Route,
    /// How many times the pages followed the chat elsewhere: what was read for
    /// where they acted before is not shown.
    route_generation: u64,
    chat: Option<Chat>,
    explorer: Option<Entity<ExplorerView>>,
    changes: Option<Entity<ChangesView>>,
    run: Option<Entity<RunView>>,
    page: Page,
    /// Whether the user sees the screen.
    visible: bool,
    /// The branch of the workspace the pages show and how many files it has
    /// changed, as last read; `None` outside git.
    git: Option<ProjectGit>,
    /// What reads the branch of the workspace the pages show and how many
    /// files it has changed, at once and every [`COUNT_POLL`] after, while the
    /// screen is seen.
    counting: Option<Task<()>>,
    navigation: Option<Task<()>>,
    /// The artifact being read, to open in the browser; a newer one replaces it.
    opening: Option<Task<()>>,
}

/// The chat of a project or of the Lead, once it showed.
struct Chat {
    view: Entity<ChatView>,
    /// Its client of the machine's host, which keeps its threads.
    store: Entity<AppStore>,
    /// Keeps the thread the chat shows whenever it changes.
    _shown: Subscription,
    opening: Option<Subscription>,
}

impl EventEmitter<Ask> for ProjectScreen {}

impl PhoneScreen for ProjectScreen {
    const ANIMATE_WHOLE_SCREEN: bool = false;

    fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        self.follow_run(cx);
        self.counting = visible.then(|| self.count_changes(cx)).flatten();
        self.navigation = self.target().filter(|_| visible).map(|target| super::follow_navigation(&self.machine, target, cx));
    }

    /// Explorer clears the query before going up a folder. From its
    /// top, and from the other pages, Back goes to the chat. A thread of the
    /// chat goes back to its list of threads.
    fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let (Some(explorer), Page::Explorer) = (&self.explorer, self.page)
            && explorer.update(cx, |explorer, cx| explorer.go_up(window, cx))
        {
            return true;
        }
        if self.page != Page::Chat {
            self.show(Page::Chat, window, cx);
            return true;
        }
        match &self.chat {
            Some(chat) if self.shown_thread(cx).is_some() => {
                chat.view.update(cx, |view, cx| view.show_threads(cx));
                true
            }
            _ => false,
        }
    }
}

impl ProjectScreen {
    /// The chat of `machine`'s Lead, in its home folder `home`, its threads kept in `chats`.
    pub(super) fn lead(machine: Entity<Machine>, home: String, chats: SharedChats, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut screen = Self::new(machine, home, None, chats);
        screen.show(Page::Chat, window, cx);
        screen
    }

    /// `project` of `machine`, on its chat, where its agents work in its
    /// folder, its threads kept in `chats`; its explorer, changes and
    /// run in the bar.
    pub(super) fn project(machine: Entity<Machine>, project: RemoteProjectInfo, chats: SharedChats, draft: Option<Draft>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut screen = Self::new(machine, project.dir.to_string_lossy().into_owned(), Some(project), chats);
        screen.open_chat(draft, window, cx);
        screen
    }

    /// The pages of folder `dir` of `machine`, `project`'s when it is one,
    /// none made yet.
    fn new(machine: Entity<Machine>, dir: String, project: Option<RemoteProjectInfo>, chats: SharedChats) -> Self {
        Self { machine, dir, chats, project, route: Route::Original, route_generation: 0, chat: None, explorer: None, changes: None, run: None, page: Page::Chat, visible: false, git: None, counting: None, navigation: None, opening: None }
    }

    /// Whose chat of its folder the screen's chat is: its project's, else the
    /// Lead's.
    fn owner(&self) -> ChatOwner {
        match &self.project {
            Some(project) => ChatOwner::Project(project.path.clone()),
            None => ChatOwner::Lead,
        }
    }

    /// A drawer selection can target a project that is already showing another
    /// thread or one of its tools. Keep its chat and pending drafts alive.
    pub(super) fn open_thread(&mut self, thread: loft_protocol::ThreadId, window: &mut Window, cx: &mut Context<Self>) {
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

    /// The chat, made the first time: on the thread it showed last, as the
    /// kept chats say, keeping the thread it shows from then on.
    fn open_chat(&mut self, draft: Option<Draft>, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat.is_some() {
            return;
        }
        let id = self.machine.read(cx).profile().id.clone();
        let scope = match &self.project {
            Some(project) => ChatScope::Project { project_path: project.path.to_string_lossy().into_owned(), kind: project.kind.clone() },
            None => ChatScope::Lead,
        };
        // Keep the draft's agent as the fallback when the new host has no default.
        let harness = draft.as_ref().map(|draft| draft.agent.clone()).unwrap_or_else(|| HarnessId(HarnessId::CLAUDE.to_owned()));
        let defaults = ChatDefaults { dir: self.dir.clone(), harness };
        let (store, view) = chat(&self.machine, defaults, scope, window, cx);
        let (title, icon) = match &self.project {
            Some(project) => (project.name.clone(), None),
            None => (self.machine.read(cx).profile().name.clone(), Some(IconName::Crown)),
        };
        view.update(cx, |view, _| view.set_list_title(title, icon));
        store.update(cx, |store, _| store.set_active_threads(Rc::new(KeptActiveThreads::new(self.chats.clone(), id.clone(), self.dir.clone(), self.owner()))));
        if let Some(project) = &self.project {
            store.update(cx, |store, cx| store.set_host_actions(HostActions { pages: true, ..HostActions::default() }, cx));
            let branches = ProjectBranches::new(self.machine.downgrade(), project.path.clone());
            store.update(cx, |store, _| store.set_thread_branches(Rc::new(branches)));
            propose_new_threads(&self.machine, project, &store, cx);
        }
        if let Some(draft) = draft {
            view.update(cx, |view, cx| view.start_new_from(draft.view, draft.thread, cx));
        } else {
            let last = self.chats.borrow().shown(&id, &self.dir, &self.owner());
            if let Some(thread) = last {
                view.update(cx, |view, cx| view.open_listed(thread, cx));
            }
        }
        let shown = remember_shown(&view, self.chats.clone(), id, self.dir.clone(), self.owner(), window, cx);
        cx.subscribe_in(&store, window, Self::follow).detach();
        store.update(cx, |store, cx| store.set_git(self.git.clone(), cx));
        self.chat = Some(Chat { view, store, _shown: shown, opening: None });
        self.follow_thread(window, cx);
    }

    /// Do what the chat's `event` asks of the phone: show a file of the
    /// machine, a turn's changes, the project's, another of its pages, a
    /// subagent, an artifact, or a link the user tapped.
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
                let machine = self.machine.read(cx).profile().id.clone();
                cx.emit(Ask::File { machine, target, path: paths::spelled_join(&cwd, rel_path) });
            }
            StoreEvent::OpenTurnDiff { path: None, .. } | StoreEvent::ShowChanges { .. } if self.project.is_some() => self.show(Page::Changes, window, cx),
            StoreEvent::ShowPage { page, .. } if self.project.is_some() => self.show(Page::of(*page), window, cx),
            StoreEvent::OpenAgent { thread_id, item_id } => {
                let subagent = cx.new(|cx| AgentView::new(store.clone(), thread_id.clone(), item_id.clone(), cx));
                cx.emit(Ask::Subagent(subagent));
            }
            StoreEvent::OpenArtifact { thread_id, title } => self.open_artifact(store, thread_id.to_string(), title, cx),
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
        let listing = self.machine.read(cx).change(&seen, move |session| async move { session.thread_choices(path).await });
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
                Ok(Some(choices)) => choices,
                Ok(None) => return failed("code-code on the project's machine is too old to set up a thread's workspace: update it there".into(), cx),
                Err(error) => return failed(format!("{error:#}"), cx),
            };
            let thread = NewThread { project, store: store.clone(), request: request.clone(), choices, seen };
            if thread_form::first_question(&thread.choices).is_some() {
                let _ = screen.update(cx, |screen, cx| cx.emit(Ask::NewThread { machine: screen.machine.read(cx).profile().id.clone(), thread }));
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
            cx.update(|cx| match read.and_then(|html| pages::serve(&key, html, cx)) {
                Ok(url) => cx.open_url(&url),
                Err(err) => {
                    let _ = store.update(cx, |store, cx| store.toast_error(format!("Could not open the artifact: {err:#}"), cx));
                }
            });
        }));
    }

    /// Show `page`, made the first time, its view loading what it shows; while
    /// the pages act nowhere, it says why. The Lead shows only its chat.
    fn show(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        let (machine, target) = (self.machine.clone(), self.target());
        self.page = match self.project {
            Some(_) => page,
            None => Page::Chat,
        };
        match (self.page, target) {
            (Page::Explorer, Some(target)) => {
                let explorer = made(&mut self.explorer, |cx| cx.new(|cx| ExplorerView::new(machine, target, window, cx)), cx);
                explorer.update(cx, |explorer, cx| explorer.load(cx));
            }
            (Page::Changes, Some(target)) => {
                let changes = made(&mut self.changes, |cx| cx.new(|cx| ChangesView::new(machine, target, window, cx)), cx);
                changes.update(cx, |changes, cx| changes.load(cx));
            }
            (Page::Run, Some(target)) => {
                made(&mut self.run, |cx| cx.new(|cx| RunView::new(machine, target, window, cx)), cx);
            }
            (Page::Chat, _) => self.open_chat(None, window, cx),
            (Page::Explorer | Page::Changes | Page::Run, None) => {}
        }
        self.follow_run(cx);
        cx.notify();
    }

    /// Tell the Run page whether the user sees it: while the screen is seen, on that page.
    fn follow_run(&self, cx: &mut Context<Self>) {
        if let Some(run) = &self.run {
            let shown = self.visible && self.page == Page::Run;
            run.update(cx, |run, cx| run.set_shown(shown, cx));
        }
    }

    /// Keep the same icon tabs in chat and on the floating project toolbar.
    fn bar(&self, window: &Window, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let insets = window.insets();
        if self.project.is_none() || !self.page.shows_toolbar(self.shown_thread(cx).is_some(), insets.ime.bottom) {
            return None;
        }
        // The floating Material toolbar hugs its contents. Reserve width
        // for its insets so the icons line up across pages.
        const HEIGHT: f32 = 56.;
        const SCALE: f32 = HEIGHT / TOOLBAR_SIZE;
        const PADDING: f32 = 8.;
        const MARGIN_Y: f32 = 8.;
        let safe = insets.effective();
        let available = window.viewport_size().width - safe.left - safe.right;
        let reserved = px(2. * TOOLBAR_MARGIN + 2. * PADDING * SCALE);
        let width = (available - reserved).clamp(px(0.), px(400.));

        let pages = TOOLBAR_ITEMS.into_iter().enumerate().map(|(index, (destination, name, label, icon))| {
            let id = ElementId::NamedChild(ElementId::from("project-pages").into(), name.into());
            let selected = destination == self.page;
            let color = if selected {
                p.foreground
            } else {
                p.muted_foreground
            };
            // Draw the bundled SVGs directly. Material remaps only Play to a much smaller glyph.
            let size = if destination == Page::Run {
                20.
            } else {
                18.
            };
            let icon = svg().path(icon.path()).size(px(size)).flex_shrink_0().text_color(color);
            let icon = if destination == Page::Changes && let Some(badge) = self.git.as_ref().and_then(|git| count_badge(git.changed_files)) {
                badge.anchor(icon).into_any_element()
            } else {
                icon.into_any_element()
            };
            let tab = Tab::new(id.clone())
                .accessibility_label(label)
                .set_position(index + 1, TOOLBAR_ITEMS.len())
                .selected(selected)
                .flex_1()
                .min_w_0()
                .h(px(47.))
                .rounded_full()
                .styles(|styles| styles.selected(|style| style.bg(p.hover)))
                .cursor_pointer()
                .child(icon)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if destination != Page::Chat || this.page != Page::Chat {
                        this.show(destination, window, cx);
                    }
                }));
            Ripple::new((id, "ripple"), tab).round().ink(p.foreground.into())
        });
        let tabs = Tabs::new("project-pages").aria_label("Project pages").flex().w(width).children(pages);
        let row = h_flex().flex_none().justify_center().h(px(HEIGHT + 2. * MARGIN_Y));
        let rem = px(BASE_PX * SCALE);
        if self.page == Page::Chat {
            return Some(row.w_full().bg(p.elevated).child(with_rem_size(rem, tabs)).into_any_element());
        }
        let bar = Toolbar::new("project-toolbar", "Project tools").item(tabs);
        Some(row.child(with_rem_size(rem, bar)).into_any_element())
    }

    /// What the pages act on: the workspace of the thread the chat showed
    /// last, when it was made in one of the project, else the project; `None`
    /// for the Lead, and while they act nowhere.
    fn target(&self) -> Option<Target> {
        self.route.target(self.project.clone()?)
    }

    /// Follow the thread the chat shows to where it works, as its store keeps
    /// it: when that is not where the pages act, they are made again for it, as
    /// they show, the branch and changes read for where they acted forgotten and
    /// read again. Nothing while the chat lists its threads.
    fn follow_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = &self.chat else {
            return;
        };
        let Some(shown) = chat.view.read(cx).shown_thread(cx) else {
            return;
        };
        let store = chat.store.read(cx);
        let thread = store.listed_threads().find(|thread| thread.id == shown);
        let route = Route::of(&shown, thread.filter(|_| !store.workspace_moving(&shown)));
        if self.project.is_none() || route == self.route {
            return;
        }
        self.route = route;
        self.route_generation += 1;
        (self.explorer, self.changes, self.run) = (None, None, None);
        self.git = None;
        chat.store.update(cx, |store, cx| store.set_git(None, cx));
        if self.page != Page::Chat {
            self.show(self.page, window, cx);
        }
        self.set_visible(self.visible, cx);
    }

    /// Read how many files the workspace the pages show has changed now and
    /// every [`COUNT_POLL`] after, each read once the one before has ended;
    /// nothing for the Lead.
    fn count_changes(&self, cx: &mut Context<Self>) -> Option<Task<()>> {
        self.project.as_ref()?;
        Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(Some(counting)) = this.update(cx, |screen, cx| screen.count(cx)) else {
                    return;
                };
                counting.await;
                cx.background_executor().timer(COUNT_POLL).await;
            }
        }))
    }

    /// Read the workspace branch for Artifacts and the changed file count
    /// for the header and bottom bar badges.
    fn count(&self, cx: &mut Context<Self>) -> Option<Task<()>> {
        let target = self.target()?;
        let generation = self.route_generation;
        let counting = self.machine.read(cx).with_session(move |session| tools::project_git(session, target));
        Some(cx.spawn(async move |this, cx| {
            if let Ok(git) = counting.await {
                let _ = this.update(cx, |this, cx| {
                    if this.route_generation != generation {
                        return;
                    }
                    if let Some(chat) = &this.chat {
                        chat.store.update(cx, |store, cx| store.set_git(git.clone(), cx));
                    }
                    this.git = git;
                    cx.notify();
                });
            }
        }))
    }

    pub(super) fn chat_view(&self) -> Option<&Entity<ChatView>> {
        self.chat.as_ref().map(|chat| &chat.view)
    }

    pub(super) fn chat_store(&self) -> Option<&Entity<AppStore>> {
        self.chat.as_ref().map(|chat| &chat.store)
    }

    /// The conversation on screen. Tool pages keep the chat alive underneath.
    pub(super) fn shown_thread(&self, cx: &gpui_kit::App) -> Option<loft_protocol::ThreadId> {
        if self.page != Page::Chat {
            return None;
        }
        self.chat.as_ref()?.view.read(cx).shown_thread(cx)
    }
}

/// What a badge says of `count` things: nothing for none, at most "99+".
fn count_badge(count: usize) -> Option<Badge> {
    (count > 0).then(|| Badge::large("changes-badge", count.to_string()).max_count(MOST_COUNTED))
}

/// The page view in `slot`, made with `make` the first time, what it asks
/// passed on to the phone.
fn made<V: EventEmitter<Ask>>(slot: &mut Option<Entity<V>>, make: impl FnOnce(&mut Context<ProjectScreen>) -> Entity<V>, cx: &mut Context<ProjectScreen>) -> Entity<V> {
    if let Some(view) = slot {
        return view.clone();
    }
    let view = make(cx);
    cx.subscribe(&view, |_, _, ask: &Ask, cx| cx.emit(ask.clone())).detach();
    *slot = Some(view.clone());
    view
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
/// threads, with a way back in its header: its store and its view.
fn chat(machine: &Entity<Machine>, defaults: ChatDefaults, scope: ChatScope, window: &mut Window, cx: &mut Context<ProjectScreen>) -> (Entity<AppStore>, Entity<ChatView>) {
    let runtime = cx.global::<AppEnv>().runtime.clone();
    let place = machine.read(cx).place();
    let store = cx.new(|cx| AppStore::new(runtime, place, defaults, scope, cx));
    let chat = cx.new(|cx| ChatView::new(store.clone(), window, cx));
    windows::embed(window.window_handle(), &store, cx);
    let screen = cx.entity().downgrade();
    chat.update(cx, |chat, _| {
        chat.set_header_start(move |cx| {
            let screen = screen.clone();
            let back = ui::header_button("chat-back", IconName::ArrowLeft, "Back", &Palette::of(cx)).on_click(move |_, _, cx| {
                let _ = screen.update(cx, |_, cx| cx.emit(Ask::Back));
            });
            with_rem_size(px(BASE_PX), back).into_any_element()
        });
    });
    (store, chat)
}

/// Keep in `chats` the thread `chat` shows, the chat of `owner` of folder `dir`
/// of `machine`, each time it changes, and have the pages follow it to the
/// workspace it works in.
fn remember_shown(chat: &Entity<ChatView>, chats: SharedChats, machine: String, dir: String, owner: ChatOwner, window: &mut Window, cx: &mut Context<ProjectScreen>) -> Subscription {
    let mut remembered = chat.read(cx).shown_thread(cx);
    cx.observe_in(chat, window, move |screen, chat, window, cx| {
        screen.follow_thread(window, cx);
        let shown = chat.read(cx).shown_thread(cx);
        if shown != remembered {
            if let Err(err) = chats.borrow_mut().set_shown(&machine, &dir, &owner, shown.clone()) {
                tracing::warn!("couldn't keep the thread the chat of {dir} shows: {err:#}");
            }
            remembered = shown;
            cx.notify();
        }
    })
}

impl Render for ProjectScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let shown: Option<AnyElement> = match self.page {
            Page::Explorer => self.explorer.clone().map(IntoElement::into_any_element),
            Page::Changes => self.changes.clone().map(IntoElement::into_any_element),
            Page::Run => self.run.clone().map(IntoElement::into_any_element),
            Page::Chat => self.chat.as_ref().map(|chat| with_rem_size(CHAT_REM_SIZE, chat.view.clone()).into_any_element()),
        };
        let shown = shown.or_else(|| {
            let (title, reason) = self.route.notice()?;
            Some(ui::page().id("route-notice").test_support().child(ui::section(title, &p)).child(ui::footnote(reason, &p)).into_any_element())
        });
        let destination = match self.shown_thread(cx) {
            Some(thread) => ElementId::from(format!("thread-{}", thread.0)),
            None => ElementId::from(("project-page", self.page as usize)),
        };
        let guard = code_code_touch_kit::page_scroll_guard(destination.clone(), window, cx);
        let content = page_enter(destination, div().flex_1().min_h_0().children(shown));
        let bar = self.bar(window, &p, cx);
        v_flex().size_full().child(guard).child(content).children(bar)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_toolbar_leaves_room_for_the_chat_keyboard() {
        assert!(!Page::Chat.shows_toolbar(false, px(0.)));
        assert!(Page::Chat.shows_toolbar(true, px(0.)));
        assert!(!Page::Chat.shows_toolbar(true, px(280.)));
        assert!(Page::Explorer.shows_toolbar(false, px(280.)));
    }

    #[test]
    fn a_badge_counts_the_changes_up_to_99_and_none_shows_nothing() {
        assert_eq!(count_badge(0).and_then(|badge| badge.text()), None);
        assert_eq!(count_badge(5).and_then(|badge| badge.text()), Some("5".into()));
        assert_eq!(count_badge(99).and_then(|badge| badge.text()), Some("99".into()));
        assert_eq!(count_badge(100).and_then(|badge| badge.text()), Some("99+".into()));
    }
}
