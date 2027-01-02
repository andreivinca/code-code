//! What a thread's work leaves besides its conversation: the artifacts it published,
//! the images its agent's replies show, its subagents and the threads it started, which the Artifacts button at the
//! end of its header lists, each as a category of its menu, with what its agent left running in
//! the background, which can be stopped there, and where the program showing the chat has no
//! other place for them, the pages of the project the thread works in. A subagent
//! opens in the program showing the chat, an artifact in the browser, an image large, a thread in its chat. When something
//! comes the user has not seen (after they last opened its menu, or after the thread
//! first showed), the button flashes twice as it fills while hovered, then a dot
//! pulses on it (on a phone, its count does) until they open its menu, where what is new is
//! marked until it closes.

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{Icon, Sizable as _, h_flex};
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, Context, DismissEvent, ElementId, Entity, Focusable as _, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use agent_chat_model::active::now_ms;
use agent_chat_model::background::{listed as background_tasks, title_line};
use agent_chat_model::items::human_duration;
use agent_chat_model::threads::started_threads as started_threads_of;
use code_code_touch_kit::{MENU_REM_SIZE, MenuSection, SheetHeader, count_tag, sheet_detail, with_rem_size};
use gpui_kit_material::components::{Badge, BadgeColor, IconButton};
use gpui_kit_material::icons::Icon as MaterialIcon;
use gpui_kit_material::tokens::typography::BASE_PX;
use loft_client::model::ThreadModel;
use loft_protocol::{BackgroundTask, ItemBody, ItemId, ThreadId, ThreadStatus, ToolKind};

use super::ChatView;
use super::threads::row_title;
use crate::artifacts::{Published, ReplyImage};
use crate::image_preview::{Pic, open_gallery};
use crate::items::subagent_status;
use crate::press::ClaimsPress as _;
use crate::spinner::Spinner;
use crate::store::{AppStore, ProjectPage};
use crate::theme::Palette;

/// How long the button flashes for what is new, and how many times.
const FLASH: Duration = Duration::from_millis(1200);
const FLASHES: f32 = 2.;

/// How much of the accent fills the button at the height of a flash on a phone, whose
/// button is small and dark; a desktop's fills as while hovered.
const PHONE_FLASH_OPACITY: f32 = 0.8;

/// What of a thread's work the user has seen: its subagents, its artifacts each at
/// one version, the images of its agent's replies and the threads it started.
pub(super) type Seen = HashSet<String>;

/// A subagent of a thread, as its menu lists it.
#[derive(Clone)]
struct Subagent {
    item: ItemId,
    title: String,
    running: bool,
    /// How long it ran, or has run so far.
    elapsed: Option<String>,
}

/// A thread this one's agent started, as its menu lists it, closed or not.
#[derive(Clone)]
struct StartedThread {
    id: ThreadId,
    title: String,
    status: ThreadStatus,
}

impl StartedThread {
    /// What the menu says of it, unless it rests.
    fn word(&self) -> Option<&'static str> {
        match self.status {
            ThreadStatus::WaitingApproval => Some("Approve"),
            ThreadStatus::Error => Some("error"),
            _ => None,
        }
    }
}

/// What the Artifacts menu of a thread lists.
struct ThreadWork {
    thread: ThreadId,
    /// How many files are changed, when any are.
    changed: Option<usize>,
    /// Whether the host offers project pages, including Changes with no files.
    pages: bool,
    /// What its agent left running, but for the subagents.
    tasks: Vec<BackgroundTask>,
    subagents: Vec<Subagent>,
    artifacts: Vec<Published>,
    images: Vec<ReplyImage>,
    /// What shows each of `images`.
    pics: Vec<Pic>,
    threads: Vec<StartedThread>,
}

impl ThreadWork {
    /// How many things of the thread's it lists, besides the project's.
    fn listed(&self) -> usize {
        self.artifacts.len() + self.images.len() + self.tasks.len() + self.subagents.len() + self.threads.len()
    }

    /// All of them, for telling what the user has not seen.
    fn all(&self) -> Seen {
        work_of(&self.subagents, &self.artifacts, &self.images, &self.threads)
    }
}

impl ChatView {
    /// Take what the thread shown has done so far as seen, the first time it shows.
    pub(super) fn see_work_first_shown(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let Some(thread) = store.selected_thread() else {
            return;
        };
        let Some(model) = thread.read(cx).model.as_ref() else {
            return;
        };
        if !self.work_seen.contains_key(&model.thread.id) {
            let seen = work_of(&subagents(model), &crate::artifacts::of_thread(model), &crate::artifacts::reply_images(model), &started_threads(store, &model.thread.id));
            self.work_seen.insert(model.thread.id.clone(), seen);
        }
    }

    /// What the Artifacts menu of the thread shown has to list; `None` when nothing.
    fn thread_work(&self, cx: &gpui_kit::App) -> Option<ThreadWork> {
        let store = self.store.read(cx);
        let actions = store.host_actions();
        let thread = store.selected_thread()?;
        let state = thread.read(cx);
        let model = state.model.as_ref()?;
        let subagents = if actions.open_agent {
            subagents(model)
        } else {
            Vec::new()
        };
        let artifacts = if actions.open_artifact {
            crate::artifacts::of_thread(model)
        } else {
            Vec::new()
        };
        let images = crate::artifacts::reply_images(model);
        let threads = started_threads(store, &model.thread.id);
        let tasks: Vec<BackgroundTask> = background_tasks(&model.thread).cloned().collect();
        let changed = store.git().map(|git| git.changed_files).filter(|count| *count > 0);
        // An open menu stays when the last task it lists ends.
        let open = self.work_shown.as_ref().is_some_and(|(shown, _)| *shown == model.thread.id);
        if !open && tasks.is_empty() && subagents.is_empty() && artifacts.is_empty() && images.is_empty() && threads.is_empty() && changed.is_none() && !actions.pages {
            return None;
        }
        let pics = images.iter().filter_map(|image| pic_of(image, model)).collect();
        Some(ThreadWork { thread: model.thread.id.clone(), changed, pages: actions.pages, tasks, subagents, artifacts, images, pics, threads })
    }

    /// Open the Artifacts menu of the thread shown, as its button does: in a sheet on a
    /// phone.
    pub(super) fn open_work(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(work) = self.thread_work(cx) else {
            self.store.update(cx, |store, cx| store.tell("This thread has no artifacts, images, subagents, threads or changed files yet.", cx));
            return;
        };
        let p = Palette::of(cx);
        let seen = self.work_seen.get(&work.thread).cloned().unwrap_or_default();
        let choices = work_menu(&self.store, &work, &seen, &p);
        self.work_shown = Some((work.thread.clone(), work.all()));
        if p.phone {
            self.open_work_sheet(&work, choices, window, cx);
        } else {
            let menu = PopupMenu::build(window, cx, move |menu, _, _| {
                choices.into_iter().fold(menu.min_w(px(280.)).max_h(px(560.)).scrollable(true), |menu, item| menu.item(item))
            });
            let closes = cx.subscribe(&menu, |this, _, _: &DismissEvent, cx| this.close_work(cx));
            menu.focus_handle(cx).focus(window, cx);
            self.work_menu = Some((menu, closes));
        }
        cx.notify();
    }

    fn open_work_sheet(&self, work: &ThreadWork, choices: Vec<PopupMenuItem>, window: &mut Window, cx: &mut Context<Self>) {
        let counts = [("Published", work.artifacts.len()), ("Images", work.pics.len()), ("Background tasks", work.tasks.len()), ("Subagents", work.subagents.len()), ("Threads", work.threads.len())];
        let view = cx.entity().downgrade();
        code_code_touch_kit::open_grouped_menu(
            SheetHeader::new("Artifacts", IconName::LayoutDashboard),
            move |section| {
                let look = match section {
                    "Published" => MenuSection::of(IconName::LayoutDashboard),
                    "Images" => MenuSection::of(IconName::Image).without_arrows().staying_open(),
                    "Background tasks" => MenuSection::of(IconName::SquareTerminal).without_arrows(),
                    "Subagents" => MenuSection::of(IconName::Bot),
                    "Threads" => MenuSection::of(IconName::MessageSquare),
                    _ => MenuSection::default(),
                };
                match counts.iter().find(|(title, _)| *title == section) {
                    Some((_, count)) => look.counting(*count),
                    None => look,
                }
            },
            choices,
            move |cx| {
                let _ = view.update(cx, |view, cx| view.close_work(cx));
            },
            window,
            cx,
        );
    }

    /// The menu closed: what it listed is seen. Open, it marks what is new.
    fn close_work(&mut self, cx: &mut Context<Self>) {
        self.work_menu = None;
        if let Some((thread_id, work)) = self.work_shown.take() {
            self.work_seen.entry(thread_id).or_default().extend(work);
        }
        cx.notify();
    }

    /// The button of the thread's Artifacts menu. On phones the project toolbar owns Changes.
    pub(super) fn render_work_menu(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let offered = self.thread_work(cx)?;
        let (listed, work) = (offered.listed(), offered.all());
        let unseen = self.work_seen.get(&offered.thread).is_none_or(|seen| !work.is_subset(seen));
        let flash = flash_id(&work);
        let button = if p.phone {
            let button = IconButton::new("thread-work", MaterialIcon::new(IconName::LayoutDashboard.path()), "Artifacts")
                .size(p.touch).rounded_full().bg(p.accent_soft);
            button.on_click(cx.listener(|this, _, window, cx| this.open_work(window, cx))).into_any_element()
        } else {
            let summary = h_flex()
                .gap_1()
                .items_center()
                .text_xs()
                .child(Icon::new(IconName::LayoutDashboard).xsmall())
                .when(listed > 0, |summary| summary.child(listed.to_string()));
            let button = Button::new("thread-work")
                .custom(p.ghost)
                .small()
                .rounded(px(8.))
                .child(summary)
                .dropdown_caret(true)
                .tooltip("Artifacts");
            let menu = self.work_menu.as_ref().map(|(menu, _)| menu.clone());
            Popover::new("thread-work-popover")
                .appearance(false)
                .overlay_closable(false)
                .anchor(gpui_kit::Anchor::TopRight)
                .open(menu.is_some())
                .on_open_change(cx.listener(|this, open: &bool, window, cx| match open {
                    true => this.open_work(window, cx),
                    false => this.close_work(cx),
                }))
                .trigger(button)
                .content(move |_, _, _| with_rem_size(MENU_REM_SIZE, div().children(menu.clone())))
                .into_any_element()
        };
        // The flash and the dot are the button's siblings, never around it: the
        // menu keeps its state by the button's place, which must not change as
        // they come and go, or the click that opens it would close it again.
        let flashing = unseen.then(|| flashing(&flash, p, cx)).flatten();
        let shown = div().relative().flex_none();
        if !p.phone {
            let dot = unseen.then(|| news_dot(flash, p, cx));
            return Some(shown.child(button).children(flashing).children(dot).into_any_element());
        }
        // A phone's flash is strong: below the button, it leaves the icon clear.
        let count = (listed > 0).then(|| count_mark(listed, unseen, cx));
        let shown = shown.children(flashing).child(button).children(count);
        Some(with_rem_size(px(BASE_PX), shown).into_any_element())
    }
}

/// The button's flash for something new, named `flash`; `None` when motion is reduced.
fn flashing(flash: &ElementId, p: &Palette, cx: &gpui_kit::App) -> Option<AnyElement> {
    if cx.reduce_motion() {
        return None;
    }
    let fill = p.accent;
    let (radius, opacity) = match p.phone {
        true => (p.touch / 2., PHONE_FLASH_OPACITY),
        false => (px(8.), crate::theme::GHOST_HOVER_OPACITY),
    };
    let flashing = div().absolute().inset_0().rounded(radius).with_animation(
        ElementId::NamedChild(flash.clone().into(), "fill".into()),
        Animation::new(FLASH),
        move |layer, at| layer.bg(fill.opacity(opacity * flashed(at))),
    );
    Some(flashing.into_any_element())
}

/// The dot that pulses on a desktop's button while there is something new, once its flash,
/// named `flash`, is over.
fn news_dot(flash: ElementId, p: &Palette, cx: &gpui_kit::App) -> AnyElement {
    let dot = div().absolute().right(px(2.)).top(px(2.)).child(crate::items::pulsing_dot(7., p));
    if cx.reduce_motion() {
        return dot.into_any_element();
    }
    dot.with_animation(ElementId::NamedChild(flash.into(), "dot".into()), Animation::new(FLASH), |dot, at| {
        dot.opacity(if at < 1. {
            0.
        } else {
            1.
        })
    })
    .into_any_element()
}

/// How many things a phone's menu lists, on its button's corner; it pulses while some are
/// new (`unseen`), unless motion is reduced.
fn count_mark(listed: usize, unseen: bool, cx: &gpui_kit::App) -> AnyElement {
    let count = Badge::large("artifacts-count", listed.to_string()).max_count(99).color(BadgeColor::Primary);
    let mark = div().absolute().top(-px(3.)).right_0();
    if !unseen || cx.reduce_motion() {
        return mark.child(count).into_any_element();
    }
    mark.child(crate::items::pulsing(move |opacity| div().opacity(opacity).child(count).into_any_element())).into_any_element()
}

/// The subagents of `model`'s thread, in the order it started them.
fn subagents(model: &ThreadModel) -> Vec<Subagent> {
    crate::artifacts::work_items(model)
        .into_iter()
        .filter(|item| item.parent_id.is_none())
        .filter_map(|item| {
            let ItemBody::ToolCall { tool_kind: ToolKind::Subagent, title, .. } = &item.body else {
                return None;
            };
            let status = subagent_status(model, item);
            Some(Subagent { item: item.id.clone(), title: title.clone(), running: status.running, elapsed: status.elapsed })
        })
        .collect()
}

/// The threads the agent of `thread` started that the chat of `store` opens, in the order
/// it started them.
fn started_threads(store: &AppStore, thread: &ThreadId) -> Vec<StartedThread> {
    let started = started_threads_of(store.workspace.threads.iter(), thread).into_iter().filter(|started| store.opens_thread(started));
    started.map(|started| StartedThread { id: started.id.clone(), title: row_title(started).to_owned(), status: started.status }).collect()
}

/// What `subagents`, `artifacts`, `images` and `threads` are, for telling what the user has
/// not seen: each subagent, each artifact at its version, each image in the reply that
/// showed it last, and each thread.
fn work_of(subagents: &[Subagent], artifacts: &[Published], images: &[ReplyImage], threads: &[StartedThread]) -> Seen {
    let subagents = subagents.iter().map(subagent_key);
    let artifacts = artifacts.iter().map(artifact_key);
    subagents.chain(artifacts).chain(images.iter().map(image_key)).chain(threads.iter().map(thread_key)).collect()
}

/// How the user's [`Seen`] names `subagent`.
fn subagent_key(subagent: &Subagent) -> String {
    format!("subagent {}", subagent.item)
}

/// How the user's [`Seen`] names `artifact`, at its version: a new version is new.
fn artifact_key(artifact: &Published) -> String {
    format!("artifact {} {:?}", artifact.key(), artifact.version)
}

/// How the user's [`Seen`] names `image`: shown again by a later reply, it is new.
fn image_key(image: &ReplyImage) -> String {
    format!("image {} {}", image.item, image.path)
}

/// How the user's [`Seen`] names `thread`.
fn thread_key(thread: &StartedThread) -> String {
    format!("thread {}", thread.id)
}

/// `image`, of a reply in `model`'s thread, to show.
fn pic_of(image: &ReplyImage, model: &ThreadModel) -> Option<Pic> {
    let path = crate::items::local_image_path(&image.path, &model.thread.cwd)?;
    Some(Pic::File { path, name: image.title.clone(), thread: Some(model.thread.id.clone()) })
}

/// The id of the button's flash for `work`: a new one whenever something comes, so the
/// flash plays once for it.
fn flash_id(work: &Seen) -> ElementId {
    let mut keys: Vec<&String> = work.iter().collect();
    keys.sort();
    let mut hasher = DefaultHasher::new();
    keys.hash(&mut hasher);
    ElementId::Name(format!("thread-work-flash-{:x}", hasher.finish()).into())
}

/// How much the button fills at point `at` (0 to 1) of its flash: up and down
/// [`FLASHES`] times, empty at the end.
fn flashed(at: f32) -> f32 {
    let phase = (at * FLASHES).fract();
    1. - (2. * phase - 1.).abs()
}

/// The project's pages the menu lists where the program showing the chat shows them
/// from it: each with its row's id, title and icon.
const PAGES: [(ProjectPage, &str, &str, IconName); 3] = [
    (ProjectPage::Explorer, "work-explorer", "Explorer", IconName::FolderTree),
    (ProjectPage::Search, "work-search", "Search", IconName::Search),
    (ProjectPage::Run, "work-run", "Run", IconName::Play),
];

/// Project actions for hosts without a toolbar, followed by published artifacts, the
/// images of replies, subagents and the threads started. What of it is not `seen` is
/// marked new.
fn work_menu(store: &Entity<AppStore>, work: &ThreadWork, seen: &Seen, p: &Palette) -> Vec<PopupMenuItem> {
    let ThreadWork { thread: thread_id, changed, pages, subagents, artifacts, images, pics, tasks, threads } = work;
    let (changed, pages) = (*changed, *pages);
    let mut menu = Vec::new();
    let toolbar = p.phone && pages;
    if !toolbar && (changed.is_some() || pages) {
        let (store, thread_id, p, count) = (store.clone(), thread_id.clone(), p.clone(), changed);
        menu.push(
            PopupMenuItem::element(move |_, _| {
                let mark = menu_icon(IconName::GitCompare, &p).text_color(p.muted_foreground).into_any_element();
                let shown = row(mark, "Changed files".to_string(), false, count.map(|count| count.to_string()), &p);
                div().id("work-changed-files").w_full().child(shown).test_support().into_any_element()
            })
            .on_click(move |_, _, cx| {
                let thread_id = thread_id.clone();
                store.update(cx, |store, cx| store.show_changes(thread_id, cx));
            }),
        );
    }
    if pages && !p.phone {
        for (page, name, title, icon) in PAGES {
            let (store, thread_id, p) = (store.clone(), thread_id.clone(), p.clone());
            menu.push(
                PopupMenuItem::element(move |_, _| {
                    let mark = menu_icon(icon, &p).text_color(p.muted_foreground).into_any_element();
                    div().id(name).w_full().child(row(mark, title.to_string(), false, None, &p)).test_support().into_any_element()
                })
                .on_click(move |_, _, cx| {
                    let thread_id = thread_id.clone();
                    store.update(cx, |store, cx| store.show_page(thread_id, page, cx));
                }),
            );
        }
    }
    if !menu.is_empty() && (!artifacts.is_empty() || !images.is_empty() || !tasks.is_empty() || !subagents.is_empty() || !threads.is_empty()) {
        menu.push(PopupMenuItem::separator());
    }
    if !artifacts.is_empty() {
        let title = if p.phone {
            "Published"
        } else {
            "Artifacts"
        };
        menu.push(section_title(title, artifacts.len(), p));
    }
    for artifact in artifacts {
        let (store, thread_id, title) = (store.clone(), thread_id.clone(), artifact.title.clone());
        let (shown, p) = (artifact.clone(), p.clone());
        let new = !seen.contains(&artifact_key(artifact));
        menu.push(
            PopupMenuItem::element(move |_, _| {
                let mark = menu_icon(IconName::LayoutDashboard, &p).text_color(p.accent).into_any_element();
                let version = if p.phone {
                    shown.version.map(|version| format!("v{version}"))
                } else {
                    Some(shown.version.map(|version| format!("v{version} ↗")).unwrap_or_else(|| "↗".to_string()))
                };
                row(mark, shown.title.clone(), new, version, &p)
            })
            .accessibility_label(title.clone())
            .on_click(move |_, _, cx| {
                let (thread_id, title) = (thread_id.clone(), title.clone());
                store.update(cx, |store, cx| store.open_artifact(thread_id, title, cx));
            }),
        );
    }
    if !images.is_empty() {
        if !artifacts.is_empty() {
            menu.push(PopupMenuItem::separator());
        }
        menu.push(section_title("Images", pics.len(), p));
    }
    for (ix, (image, pic)) in images.iter().zip(pics).enumerate() {
        let (title, pics) = (image.title.clone(), pics.to_vec());
        let (shown, pic, p) = (title.clone(), pic.clone(), p.clone());
        let new = !seen.contains(&image_key(image));
        menu.push(
            PopupMenuItem::element(move |_, _| {
                row(pic.thumbnail(thumbnail_size(&p)), shown.clone(), new, None, &p)
            })
            .accessibility_label(title)
            .on_click(move |_, window, cx| open_gallery(pics.clone(), ix, window, cx)),
        );
    }
    if !tasks.is_empty() {
        if !artifacts.is_empty() || !images.is_empty() {
            menu.push(PopupMenuItem::separator());
        }
        menu.push(section_title("Background tasks", tasks.len(), p));
        menu.extend(tasks.iter().map(|task| task_item(store, thread_id, task, p)));
    }
    if !subagents.is_empty() && (!artifacts.is_empty() || !images.is_empty() || !tasks.is_empty()) {
        menu.push(PopupMenuItem::separator());
    }
    if !subagents.is_empty() {
        menu.push(section_title("Subagents", subagents.len(), p));
    }
    for subagent in subagents {
        let (store, thread_id, item) = (store.clone(), thread_id.clone(), subagent.item.clone());
        let (shown, p) = (subagent.clone(), p.clone());
        let new = !seen.contains(&subagent_key(subagent));
        menu.push(
            PopupMenuItem::element(move |_, _| {
                let mark = match shown.running {
                    true => Spinner::new().xsmall().color(p.accent).into_any_element(),
                    false => menu_icon(IconName::Bot, &p).text_color(p.muted_foreground).into_any_element(),
                };
                row(mark, shown.title.clone(), new, shown.elapsed.clone(), &p)
            })
            .on_click(move |_, _, cx| {
                let (thread_id, item) = (thread_id.clone(), item.clone());
                store.update(cx, |store, cx| store.open_agent(thread_id, item, cx));
            }),
        );
    }
    if !threads.is_empty() {
        if !artifacts.is_empty() || !images.is_empty() || !tasks.is_empty() || !subagents.is_empty() {
            menu.push(PopupMenuItem::separator());
        }
        menu.push(section_title("Threads", threads.len(), p));
    }
    for thread in threads {
        let (store, shown, p) = (store.clone(), thread.clone(), p.clone());
        let (id, new) = (thread.id.clone(), !seen.contains(&thread_key(thread)));
        menu.push(
            PopupMenuItem::element(move |_, _| {
                let mark = match shown.status {
                    ThreadStatus::Running => Spinner::new().xsmall().color(p.accent).into_any_element(),
                    _ => menu_icon(IconName::MessageSquare, &p).text_color(p.muted_foreground).into_any_element(),
                };
                let name = SharedString::from(format!("work-thread-{}", shown.id));
                div().id(name).w_full().child(row(mark, shown.title.clone(), new, shown.word().map(str::to_owned), &p)).test_support().into_any_element()
            })
            .accessibility_label(thread.title.clone())
            .on_click(move |_, _, cx| {
                let id = id.clone();
                store.update(cx, |store, cx| store.open_thread(id, cx));
            }),
        );
    }
    if p.phone && menu.is_empty() {
        let muted = p.muted_foreground;
        menu.push(PopupMenuItem::element(move |_, _| {
            div().id("work-empty").w_full().text_color(muted).child("No artifacts, subagents or threads yet.").test_support().into_any_element()
        }));
    }
    menu
}

/// The row of `task`, which `thread_id`'s agent left running: how long it has run and what
/// stops it, for as long as it does. Choosing it shows its call in the conversation.
fn task_item(store: &Entity<AppStore>, thread_id: &ThreadId, task: &BackgroundTask, p: &Palette) -> PopupMenuItem {
    let label = title_line(&task.title);
    let (title, shown_store, shown_thread, shown, p) = (label.clone(), store.clone(), thread_id.clone(), task.clone(), p.clone());
    let item = PopupMenuItem::element(move |_, cx| {
        let running = is_running(&shown_store, &shown_thread, &shown.id, cx);
        let mark = match running {
            true => Spinner::new().xsmall().color(p.accent).into_any_element(),
            false => menu_icon(IconName::Check, &p).text_color(p.muted_foreground).into_any_element(),
        };
        let detail = match running {
            true => human_duration(now_ms() - shown.started_at_ms),
            false => "Ended".to_owned(),
        };
        let stop = (running && shown.stoppable).then(|| stop_button(&shown_store, &shown_thread, &shown.id, &p));
        h_flex()
            .id(SharedString::from(format!("work-task-{}", shown.id)))
            .w_full()
            .gap_1()
            .items_center()
            .child(div().flex_1().min_w_0().child(row(mark, title.clone(), false, Some(detail), &p)))
            .children(stop)
            .test_support()
            .into_any_element()
    })
    .accessibility_label(label);
    let Some(call) = task.item_id.clone() else {
        return item;
    };
    let (store, thread_id) = (store.clone(), thread_id.clone());
    item.on_click(move |_, _, cx| {
        if let Some(thread) = store.read(cx).threads.get(&thread_id).cloned() {
            thread.update(cx, |thread, cx| thread.show_call(call.clone(), cx));
        }
    })
}

/// Whether the task `task` of `thread` still runs: it may end while its menu is open.
fn is_running(store: &Entity<AppStore>, thread: &ThreadId, task: &str, cx: &gpui_kit::App) -> bool {
    let thread = store.read(cx).threads.get(thread).and_then(|state| state.read(cx).model.as_ref());
    thread.is_some_and(|model| model.thread.background_tasks.iter().any(|running| running.id == task))
}

fn stop_button(store: &Entity<AppStore>, thread_id: &ThreadId, task: &str, p: &Palette) -> AnyElement {
    let (store, thread_id, task) = (store.clone(), thread_id.clone(), task.to_owned());
    let size = match p.phone {
        true => p.touch,
        false => px(20.),
    };
    div()
        .id(SharedString::from(format!("stop-task-{task}")))
        .role(gpui_kit::Role::Button)
        .aria_label("Stop")
        .flex_none()
        .size(size)
        .rounded(px(5.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_color(p.muted_foreground)
        .hover(|button| button.bg(p.hover).text_color(p.danger))
        .child(menu_icon(IconName::CircleStop, p))
        .claims_press()
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            store.update(cx, |store, cx| store.stop_background_task(thread_id.clone(), task.clone(), cx));
        })
        .test_support()
        .into_any_element()
}

/// The title of a section that lists `count` things, with a tag saying so. A phone's sheet
/// starts a group at each label and draws the tag itself ([`MenuSection::counting`]).
fn section_title(title: &'static str, count: usize, p: &Palette) -> PopupMenuItem {
    if p.phone {
        return PopupMenuItem::label(title);
    }
    PopupMenuItem::element(move |_, _| {
        h_flex().id(format!("work-section-{title}")).test_support().cursor_default().items_center().gap_2().child(title).child(count_tag(count)).into_any_element()
    })
    .accessibility_label(format!("{title}, {count}"))
    .disabled(true)
}

fn menu_icon(name: IconName, p: &Palette) -> Icon {
    let icon = Icon::new(name);
    if p.phone {
        icon.with_size(px(20.))
    } else {
        icon.xsmall()
    }
}

/// How large the menu shows an image before its title.
fn thumbnail_size(p: &Palette) -> Pixels {
    if p.phone {
        px(36.)
    } else {
        px(20.)
    }
}

/// The most a row of a desktop's menu is wide, which bounds the menu: the menu's own limit
/// would leave a row with a longer title as wide as that, cut at the menu's edge.
const ROW_WIDTH: Pixels = px(396.);

/// A row of the menu: `mark`, `title`, cut short where it doesn't fit, and at its end
/// whether it is `new` and `detail`.
fn row(mark: AnyElement, title: String, new: bool, detail: Option<String>, p: &Palette) -> AnyElement {
    let new_mark = div()
        .flex_none()
        .px_1p5()
        .rounded(px(5.))
        .bg(p.accent_soft)
        .text_xs()
        .when(p.phone, sheet_detail)
        .text_color(p.accent)
        .font_weight(FontWeight::MEDIUM)
        .child("New");
    h_flex()
        .w_full()
        .map(|row| match p.phone {
            true => row.gap(px(14.)),
            // As much as the menu leaves before the mark.
            false => row.gap_3().max_w(ROW_WIDTH),
        })
        .items_center()
        .child(div().flex_none().child(mark))
        .child(div().flex_1().min_w_0().truncate().when(new, |title| title.font_weight(FontWeight::SEMIBOLD)).child(title))
        .when(new, |row| row.child(new_mark))
        .children(detail.map(|detail| div().flex_none().text_xs().when(p.phone, sheet_detail).text_color(p.muted_foreground).child(detail)))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::flashed;

    #[test]
    fn the_button_fills_twice_and_ends_empty() {
        let fills: Vec<f32> = [0., 0.25, 0.5, 0.75, 1.].into_iter().map(flashed).collect();
        assert_eq!(fills, [0., 1., 0., 1., 0.]);
    }
}
