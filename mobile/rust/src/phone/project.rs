//! A project opens on its list of threads. A thread has Artifacts in its
//! header and project icons below its composer. Explorer, Changes and
//! Run use the thread's workspace, as do the pages a server of data has in
//! their place ([`data`]); opened from the list of threads, which has the same
//! icons, they use the project's own folder, on the branch it is on. The machine's
//! Lead has only its chat, and a copy tests run on has none: it opens on its files.

mod branches;
mod changes;
mod chat;
mod data;
mod explorer;
mod route;
mod run;
mod toolbar;

use std::time::Duration;

use agent_chat_ui::chat::ChatView;
use agent_chat_ui::store::{AppStore, ProjectGit, ProjectPage};
use code_code_core::plugin::remote::RemoteProjectInfo;
use code_code_remote_client::Session;
use code_code_touch_kit::with_rem_size;
use gpui_kit::component::v_flex;
use gpui_kit::{AnyElement, App, AppContext as _, Context, ElementId, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, Styled as _, Task, TestSupportExt as _, Window, div, px};
use gpui_kit_material::motion::page_enter;
use loft_protocol::ThreadId;

use self::changes::ChangesView;
use self::chat::Chat;
use self::data::DataPages;
use self::explorer::ExplorerView;
use self::route::Route;
use self::run::RunView;
use super::colors::Palette;
use super::navigation::follow_navigation;
use super::project_picker::Draft;
use super::{Ask, PhoneScreen, ui};
use crate::chats::{ChatKey, SharedChats};
use crate::machine::Machine;
use crate::tools::{self, Target};

/// The size of a rem in the chat, which measures its text, buttons and icons
/// in rems: a fifth larger than the window's, for reading on a phone.
pub(super) const CHAT_REM_SIZE: Pixels = px(19.);

/// How often the seen screen reads how many files the project has changed.
const COUNT_POLL: Duration = Duration::from_secs(5);

/// A page of a project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Chat,
    Explorer,
    Changes,
    Run,
    /// The tree of a server of data: its databases, their tables.
    Data,
    /// The queries of a server of data with their results, and the rows opened from its tree.
    Query,
}

impl Page {
    /// The pages of a project of files, in the order of the bar.
    const OF_FILES: [Page; 4] = [Page::Explorer, Page::Changes, Page::Run, Page::Chat];

    /// The pages of a copy another machine sent to run its tests on.
    const OF_TESTS: [Page; 2] = [Page::Explorer, Page::Run];

    /// The pages of a project that is a server of data.
    const OF_DATA: [Page; 3] = [Page::Data, Page::Query, Page::Chat];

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
    /// Which chat it shows.
    key: ChatKey,
    /// Where the chat's threads are kept.
    chats: SharedChats,
    /// The project; `None` for the Lead, which has only its chat.
    project: Option<RemoteProjectInfo>,
    /// Where the pages act: the workspace of the thread the chat is on, as
    /// of where it was heard to work, else the project's own.
    route: Route,
    /// How many times the pages followed the chat elsewhere: what was read for
    /// where they acted before is not shown.
    route_generation: u64,
    chat: Option<Chat>,
    tools: Tools,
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
    /// The machine's connection as last heard of: through a new one, what a page of data
    /// shows is read again, as what is done on it goes through the connection it was read by.
    session: Option<Session>,
    /// The artifact being read, to open in the browser; a newer one replaces it.
    opening: Option<Task<()>>,
}

/// The pages that act on the workspace shown, each once it showed.
#[derive(Default)]
struct Tools {
    explorer: Option<Entity<ExplorerView>>,
    changes: Option<Entity<ChangesView>>,
    run: Option<Entity<RunView>>,
    data: DataPages,
}

impl EventEmitter<Ask> for ProjectScreen {}

impl PhoneScreen for ProjectScreen {
    const ANIMATE_WHOLE_SCREEN: bool = false;

    fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        self.tell_shown(cx);
        self.counting = visible.then(|| self.count_changes(cx)).flatten();
        self.navigation = self.target().filter(|_| visible).map(|target| follow_navigation(&self.machine, target, cx));
    }

    /// Explorer clears the query before going up a folder, and a server's tree
    /// its filter before going up a level. From their top, and from the other pages, Back
    /// goes to the page it opened on, the chat when it has one. A thread of the chat goes
    /// back to its list of threads.
    fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let went_up = match self.page {
            Page::Explorer => self.tools.explorer.as_ref().is_some_and(|explorer| explorer.update(cx, |explorer, cx| explorer.go_up(window, cx))),
            Page::Data => self.tools.data.tree.as_ref().is_some_and(|tree| tree.update(cx, |tree, cx| tree.go_up(window, cx))),
            Page::Chat | Page::Changes | Page::Run | Page::Query => false,
        };
        if went_up {
            return true;
        }
        if self.page != self.first_page() {
            self.show(self.first_page(), window, cx);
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
        let key = ChatKey::lead(machine.read(cx).id(), home);
        cx.observe(&machine, |screen, _, cx| screen.title_chat(cx)).detach();
        let mut screen = Self::new(machine, key, None, chats);
        screen.show(Page::Chat, window, cx);
        screen
    }

    /// `project` of `machine`, on its chat, where its agents work in its
    /// folder, its threads kept in `chats`; its other pages in the bar. A copy tests run on
    /// has no chat: it opens on its files.
    pub(super) fn project(machine: Entity<Machine>, project: RemoteProjectInfo, chats: SharedChats, draft: Option<Draft>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let key = ChatKey::project(machine.read(cx).id(), &project);
        cx.observe_in(&machine, window, |screen, _, window, cx| screen.follow_machine(window, cx)).detach();
        let session = machine.read(cx).session();
        let mut screen = Self { session, ..Self::new(machine, key, Some(project), chats) };
        match screen.first_page() {
            Page::Chat => screen.open_chat(draft, window, cx),
            page => screen.show(page, window, cx),
        }
        screen
    }

    /// The screen of the chat `key` of `machine`, `project`'s when it is one, no page
    /// made yet.
    fn new(machine: Entity<Machine>, key: ChatKey, project: Option<RemoteProjectInfo>, chats: SharedChats) -> Self {
        Self {
            machine,
            key,
            chats,
            project,
            route: Route::Original,
            route_generation: 0,
            chat: None,
            tools: Tools::default(),
            page: Page::Chat,
            visible: false,
            git: None,
            counting: None,
            navigation: None,
            session: None,
            opening: None,
        }
    }

    /// The page it opens on.
    fn first_page(&self) -> Page {
        match &self.project {
            Some(project) if project.tests_of.is_some() => Page::Explorer,
            _ => Page::Chat,
        }
    }

    /// The pages it has, as what its project's kind has on its machine asks; the Lead has
    /// only its chat.
    fn pages(&self, cx: &App) -> &'static [Page] {
        let Some(project) = &self.project else {
            return &[Page::Chat];
        };
        if project.tests_of.is_some() {
            return &Page::OF_TESTS;
        }
        let has = self.machine.read(cx).capabilities(&project.kind);
        match has.tree || has.runs_text {
            true => &Page::OF_DATA,
            false => &Page::OF_FILES,
        }
    }

    /// The machine connected, or was lost: the pages of the project may only now be
    /// known, and a page of data is read again through a new connection.
    fn follow_machine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.pages(cx).contains(&self.page) {
            self.show(self.first_page(), window, cx);
        }
        let session = self.machine.read(cx).session();
        let reconnected = session.is_some() && session != self.session;
        self.session = session.or(self.session.take());
        if reconnected && matches!(self.page, Page::Data | Page::Query) {
            self.show(self.page, window, cx);
        }
        cx.notify();
    }

    /// Show `page`, made the first time, its view loading what it shows; while
    /// the pages act nowhere, it says why. A page the project doesn't have leaves the
    /// one shown.
    fn show(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if !self.pages(cx).contains(&page) {
            return;
        }
        let (machine, target) = (self.machine.clone(), self.target());
        self.page = page;
        match (self.page, target) {
            (Page::Explorer, Some(target)) => {
                let explorer = made(&mut self.tools.explorer, |cx| cx.new(|cx| ExplorerView::new(machine, target, window, cx)), cx);
                explorer.update(cx, |explorer, cx| explorer.load(cx));
            }
            (Page::Changes, Some(target)) => {
                let changes = made(&mut self.tools.changes, |cx| cx.new(|cx| ChangesView::new(machine, target, window, cx)), cx);
                let thread = self.chat.as_ref().and_then(|chat| {
                    let id = chat.view.read(cx).shown_thread(cx)?;
                    chat.store.read(cx).threads.get(&id).cloned()
                });
                changes.update(cx, |changes, cx| changes.show(thread, cx));
            }
            (Page::Run, Some(target)) => {
                made(&mut self.tools.run, |cx| cx.new(|cx| RunView::new(machine, target, cx)), cx);
            }
            (Page::Data, Some(target)) => self.tree_page(target, window, cx).update(cx, |tree, cx| tree.load(cx)),
            (Page::Query, Some(target)) => self.documents_page(target, cx).update(cx, |documents, cx| documents.load(window, cx)),
            (Page::Chat, _) => self.open_chat(None, window, cx),
            (Page::Explorer | Page::Changes | Page::Run | Page::Data | Page::Query, None) => {}
        }
        self.tell_shown(cx);
        cx.notify();
    }

    /// Tell the Run and Query pages whether the user sees them: while the screen is
    /// seen, on that page.
    fn tell_shown(&self, cx: &mut Context<Self>) {
        if let Some(run) = &self.tools.run {
            let shown = self.visible && self.page == Page::Run;
            run.update(cx, |run, cx| run.set_shown(shown, cx));
        }
        if let Some(documents) = &self.tools.data.documents {
            let shown = self.visible && self.page == Page::Query;
            documents.update(cx, |documents, cx| documents.set_shown(shown, cx));
        }
    }

    /// What the pages act on: the workspace of the thread the chat is
    /// on, when it was made in one of the project, else the project; `None`
    /// for the Lead, and while they act nowhere.
    fn target(&self) -> Option<Target> {
        self.route.target(self.project.clone()?)
    }

    /// Follow the thread the chat shows to where it works, as its store keeps
    /// it, or to the project's own folder while the chat shows none: when that is
    /// not where the pages act, they are made again for it, as
    /// they show, the branch and changes read for where they acted forgotten and
    /// read again.
    fn follow_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = &self.chat else {
            return;
        };
        let store = chat.store.read(cx);
        let route = match chat.view.read(cx).shown_thread(cx) {
            Some(shown) => {
                let thread = store.listed_threads().find(|thread| thread.id == shown);
                Route::of(&shown, thread.filter(|_| !store.workspace_moving(&shown)))
            }
            None => Route::Original,
        };
        if self.project.is_none() || route == self.route {
            return;
        }
        self.route = route;
        self.route_generation += 1;
        self.tools = Tools::default();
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
    /// for the header and bottom bar badges; nothing for a project without Changes.
    fn count(&self, cx: &mut Context<Self>) -> Option<Task<()>> {
        let target = self.target().filter(|_| self.pages(cx).contains(&Page::Changes))?;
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

    /// Whether the chat, on screen or under a tool page, lists its threads.
    fn lists_threads(&self, cx: &App) -> bool {
        self.chat.as_ref().is_some_and(|chat| chat.view.read(cx).lists_threads())
    }

    /// The conversation on screen. Tool pages keep the chat alive underneath.
    pub(super) fn shown_thread(&self, cx: &App) -> Option<ThreadId> {
        if self.page != Page::Chat {
            return None;
        }
        self.chat.as_ref()?.view.read(cx).shown_thread(cx)
    }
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

impl Render for ProjectScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let shown: Option<AnyElement> = match self.page {
            Page::Explorer => self.tools.explorer.clone().map(IntoElement::into_any_element),
            Page::Changes => self.tools.changes.clone().map(IntoElement::into_any_element),
            Page::Run => self.tools.run.clone().map(IntoElement::into_any_element),
            Page::Data => self.tools.data.tree.clone().map(IntoElement::into_any_element),
            Page::Query => self.tools.data.documents.clone().map(IntoElement::into_any_element),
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
