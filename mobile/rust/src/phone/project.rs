//! A project of a machine, or its Lead: the chat shared with the desktop,
//! and for a project its explorer, search, changes and run. A project opens
//! on the list of them ([`ProjectMenu`]), each a page above it; a page other
//! than the chat has a bar at the bottom, as Sabra2's, that switches to the
//! others, and the chat's own round button at its end. The Lead has only its
//! chat.

mod changes;
mod explorer;
mod menu;
mod run;
mod search;

use std::rc::Rc;

use agent_chat_ui::chat::ChatView;
use agent_chat_ui::store::{AppStore, HostActions, Open, StoreEvent};
use agent_chat_ui::theme::Palette;
use agent_chat_ui::windows::{self, AppEnv};
use code_code_core::plugin::remote::RemoteProjectInfo;
use gpui_kit::assets::IconName;
use gpui_kit::component::v_flex;
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Pixels, Render, Styled as _, Subscription, Window, div, px};
use loft_protocol::HarnessId;

use super::rem_size::with_rem_size;
use super::{Ask, PhoneScreen, ui};
use crate::chats::{KeptActiveThreads, SharedChats};
use crate::machine::Machine;

use self::changes::ChangesView;
use self::explorer::ExplorerView;
pub(super) use self::menu::ProjectMenu;
use self::run::RunView;
use self::search::SearchView;

/// The size of a rem in the chat, which measures its text, buttons and icons
/// in rems: a fifth larger than the window's, for reading on a phone.
const CHAT_REM_SIZE: Pixels = px(19.);

/// A page of a project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Chat,
    Explorer,
    Search,
    Changes,
    Run,
}

impl Page {
    /// Every page, as the project's list shows them.
    const ALL: [Page; 5] = [Page::Chat, Page::Explorer, Page::Search, Page::Changes, Page::Run];

    /// The pages the bottom bar switches between; the chat has its own button.
    const BAR: [Page; 4] = [Page::Explorer, Page::Search, Page::Changes, Page::Run];

    /// What its row and its place in the bar say.
    fn label(self) -> &'static str {
        match self {
            Page::Chat => "Chat",
            Page::Explorer => "Explorer",
            Page::Search => "Search",
            Page::Changes => "Changes",
            Page::Run => "Run",
        }
    }

    /// The icon of its row and of its place in the bar.
    fn icon(self) -> IconName {
        match self {
            Page::Chat => IconName::MessageSquare,
            Page::Explorer => IconName::FolderTree,
            Page::Search => IconName::Search,
            Page::Changes => IconName::GitCompare,
            Page::Run => IconName::Play,
        }
    }

    /// How its row and its place in the bar are named (`menu-…`, `page-…`).
    fn name(self) -> &'static str {
        match self {
            Page::Chat => "chat",
            Page::Explorer => "explorer",
            Page::Search => "search",
            Page::Changes => "changes",
            Page::Run => "run",
        }
    }
}

/// The screen of a project's pages, or of the Lead's chat.
pub struct ProjectScreen {
    /// The machine's profile id.
    machine: String,
    /// The project; `None` for the Lead.
    project: Option<RemoteProjectInfo>,
    chat: Entity<ChatView>,
    /// The project's pages besides the chat; `None` for the Lead, which has none.
    review: Option<Review>,
    page: Page,
    /// Whether the user sees the screen.
    visible: bool,
    /// Keeps the thread the chat shows whenever it changes.
    _shown: Subscription,
}

/// A project's pages besides its chat.
struct Review {
    explorer: Entity<ExplorerView>,
    search: Entity<SearchView>,
    changes: Entity<ChangesView>,
    run: Entity<RunView>,
}

impl EventEmitter<Ask> for ProjectScreen {}

impl PhoneScreen for ProjectScreen {
    fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        self.follow_run(cx);
    }
}

impl ProjectScreen {
    /// The chat of `machine`'s Lead, in its home folder `home`, its threads kept in `chats`.
    pub(super) fn lead(machine: Entity<Machine>, home: String, chats: SharedChats, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new(machine, home, None, chats, window, cx)
    }

    /// `project` of `machine`: its chat, where its agents work in its folder,
    /// its threads kept in `chats`, its explorer, search, changes and run.
    pub(super) fn project(machine: Entity<Machine>, project: RemoteProjectInfo, chats: SharedChats, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new(machine, project.dir.to_string_lossy().into_owned(), Some(project), chats, window, cx)
    }

    /// The chat of folder `dir` of `machine`, on the thread it showed last as
    /// `chats` keeps it, with `project`'s pages beside it.
    fn new(machine: Entity<Machine>, dir: String, project: Option<RemoteProjectInfo>, chats: SharedChats, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let id = machine.read(cx).profile().id.clone();
        let (store, chat) = chat(&machine, dir.clone(), window, cx);
        store.update(cx, |store, _| store.set_active_threads(Rc::new(KeptActiveThreads::new(chats.clone(), id.clone(), dir.clone()))));
        let last = chats.borrow().shown(&id, &dir);
        if let Some(thread) = last {
            chat.update(cx, |chat, cx| chat.open_listed(thread, cx));
        }
        let shown = remember_shown(&chat, chats, id, dir, cx);
        cx.subscribe_in(&store, window, Self::follow).detach();
        let review = project.clone().map(|project| {
            let explorer = cx.new(|_| ExplorerView::new(machine.clone(), project.clone()));
            let search = cx.new(|cx| SearchView::new(machine.clone(), project.clone(), window, cx));
            let changes = cx.new(|cx| ChangesView::new(machine.clone(), project.clone(), window, cx));
            let run = cx.new(|_| RunView::new(machine.clone(), project));
            cx.subscribe(&explorer, |_, _, ask: &Ask, cx| cx.emit(ask.clone())).detach();
            cx.subscribe(&search, |_, _, ask: &Ask, cx| cx.emit(ask.clone())).detach();
            cx.subscribe(&changes, |_, _, ask: &Ask, cx| cx.emit(ask.clone())).detach();
            cx.subscribe(&run, |_, _, ask: &Ask, cx| cx.emit(ask.clone())).detach();
            Review { explorer, search, changes, run }
        });
        let machine = machine.read(cx).profile().id.clone();
        Self { machine, project, chat, review, page: Page::Chat, visible: false, _shown: shown }
    }

    /// Do what the chat's `event` asks of the phone: show a file of the
    /// machine, a turn's changes, or a link the user tapped.
    fn follow(&mut self, store: &Entity<AppStore>, event: &StoreEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            StoreEvent::OpenFile { thread_id, rel_path } | StoreEvent::OpenTurnDiff { thread_id, path: Some(rel_path), .. } => {
                let Some(cwd) = store.read(cx).thread_cwd(thread_id, cx) else {
                    return;
                };
                cx.emit(Ask::File { machine: self.machine.clone(), project: self.project.clone(), path: join(&cwd, rel_path) });
            }
            StoreEvent::OpenTurnDiff { path: None, .. } if self.review.is_some() => self.show(Page::Changes, window, cx),
            StoreEvent::Browse { url } => cx.open_url(url),
            _ => {}
        }
    }

    /// Show `page`, its view loading what it shows.
    pub(super) fn show(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.page = page;
        if let Some(review) = &self.review {
            match page {
                Page::Chat => {}
                Page::Explorer => review.explorer.update(cx, |explorer, cx| explorer.load(cx)),
                Page::Search => review.search.update(cx, |search, cx| search.load(window, cx)),
                Page::Changes => review.changes.update(cx, |changes, cx| changes.load(cx)),
                Page::Run => {}
            }
        }
        self.follow_run(cx);
        cx.notify();
    }

    /// Tell the Run page whether the user sees it: while the screen is seen, on that page.
    fn follow_run(&self, cx: &mut Context<Self>) {
        if let Some(review) = &self.review {
            let shown = self.visible && self.page == Page::Run;
            review.run.update(cx, |run, cx| run.set_shown(shown, cx));
        }
    }

    /// The bottom bar of a project's page other than the chat: the other pages,
    /// and the chat's round button at its end.
    fn bar(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.review.is_none() || self.page == Page::Chat {
            return None;
        }
        let pages = Page::BAR.map(|page| {
            let id = format!("page-{}", page.name());
            ui::bar_item(id, page.icon(), page.label(), self.page == page, p, cx.listener(move |this, _, window, cx| this.show(page, window, cx)))
        });
        let chat = ui::bar_button("page-chat", Page::Chat.icon(), p, cx.listener(|this, _, window, cx| this.show(Page::Chat, window, cx)));
        Some(ui::bar(pages, chat, p).into_any_element())
    }
}

/// The chat of folder `dir` of `machine`, starting on its list of threads,
/// with a way back in its header: its store and its view.
fn chat(machine: &Entity<Machine>, dir: String, window: &mut Window, cx: &mut Context<ProjectScreen>) -> (Entity<AppStore>, Entity<ChatView>) {
    let runtime = cx.global::<AppEnv>().runtime.clone();
    let place = machine.read(cx).place();
    let open = Open::List { dir, harness: HarnessId(HarnessId::CLAUDE.to_owned()) };
    let store = cx.new(|cx| {
        let mut store = AppStore::new(runtime, place, open, cx);
        store.set_host_actions(HostActions { open_agent: false, open_artifact: false }, cx);
        store
    });
    let chat = cx.new(|cx| ChatView::new(store.clone(), true, window, cx));
    windows::embed(window.window_handle(), &store, cx);
    let screen = cx.entity().downgrade();
    chat.update(cx, |chat, _| {
        chat.set_header_start(move |cx| {
            let screen = screen.clone();
            ui::header_button("chat-back", gpui_kit::assets::IconName::ArrowLeft, &Palette::of(cx))
                .on_click(move |_, _, cx| {
                    let _ = screen.update(cx, |_, cx| cx.emit(Ask::Back));
                })
                .into_any_element()
        });
    });
    (store, chat)
}

/// Keep in `chats` the thread `chat` shows, the chat of folder `dir` of
/// `machine`, each time it changes.
fn remember_shown(chat: &Entity<ChatView>, chats: SharedChats, machine: String, dir: String, cx: &mut Context<ProjectScreen>) -> Subscription {
    let mut remembered = chat.read(cx).shown_thread(cx);
    cx.observe(chat, move |_, chat, cx| {
        let shown = chat.read(cx).shown_thread(cx);
        if shown != remembered {
            if let Err(err) = chats.borrow_mut().set_shown(&machine, &dir, shown.clone()) {
                tracing::warn!("couldn't keep the thread the chat of {dir} shows: {err:#}");
            }
            remembered = shown;
        }
    })
}

/// The file `rel` of the machine's folder `dir`, as the machine writes paths
/// (Windows' too): `rel` itself when it is whole.
fn join(dir: &str, rel: &str) -> String {
    let whole = rel.starts_with(['/', '\\']) || rel.as_bytes().get(1) == Some(&b':');
    if whole {
        return rel.to_owned();
    }
    let separator = if dir.contains('\\') && !dir.contains('/') { '\\' } else { '/' };
    format!("{}{separator}{rel}", dir.trim_end_matches(['/', '\\']))
}

impl Render for ProjectScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let shown: AnyElement = match (&self.review, self.page) {
            (Some(review), Page::Explorer) => review.explorer.clone().into_any_element(),
            (Some(review), Page::Search) => review.search.clone().into_any_element(),
            (Some(review), Page::Changes) => review.changes.clone().into_any_element(),
            (Some(review), Page::Run) => review.run.clone().into_any_element(),
            _ => with_rem_size(CHAT_REM_SIZE, self.chat.clone()).into_any_element(),
        };
        let bar = self.bar(&p, cx);
        v_flex().size_full().child(div().flex_1().min_h_0().child(shown)).children(bar)
    }
}

#[cfg(test)]
mod tests {
    use super::join;

    #[test]
    fn a_file_is_named_as_its_machine_names_it() {
        assert_eq!(join("/home/me/api", "src/session.rs"), "/home/me/api/src/session.rs");
        assert_eq!(join("C:\\work\\api\\", "src\\session.rs"), "C:\\work\\api\\src\\session.rs");
        assert_eq!(join("C:\\work\\api", "D:\\other.rs"), "D:\\other.rs");
        assert_eq!(join("/home/me/api", "/etc/hosts"), "/etc/hosts");
    }
}
