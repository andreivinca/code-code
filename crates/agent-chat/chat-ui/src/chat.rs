// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf: crates/loft-ui/src/workspace.rs (`render_thread`, `composer_for`, `submit`, `steer_or_approve`, `ask_forms_for`, `answer`, `round_button`, `composer_placeholder`, the composer's attachments, pastes, completion, model picker and context ring), and changed: one thread in its own window, without sidebar, panels, dictation, notes, the Prompt Library or the app's own commands, and its shortcuts in a key context of their own (`AgentChat`), and a header with an Artifacts menu of the thread's artifacts and subagents (`work.rs`), and a flat composer on desktop and a floating composer on phones, and the turn map's ticks within the conversation's height, and on a phone a composer row of only a round attach button, a pill of the model that opens its sheet, and send, which takes stop's place while the agent works once a message is typed, to queue it, and the thread switch in a desktop program's title bar instead of the header (`active.rs`), and where the thread works beside its title (`destination.rs`).
//! The chat window: the thread's timeline, the approvals and questions
//! waiting for you, and the composer under them.

mod active;
mod compose;
mod destination;
mod find;
pub(crate) mod threads;
mod work;

pub use threads::{Family, families, in_family_order};
pub use active::{ActiveList, SwitchRow, ThreadSearch, ThreadSwitch, drawer_button, thread_buttons};

use self::threads::Screen;
use crate::items::render_row;
use crate::press::ClaimsPress as _;
use crate::spinner::Spinner;
use crate::store::{AppStore, ConnState, StoreEvent, ThreadState};
use crate::theme::Palette;
use crate::workspace::{
    ApproveOnce, ApproveSession, DenyRequest, FindInThread, Interrupt, SteerMessage, harness_name,
    pretty_model,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::message_scroller::MessageScroller;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, AppContext as _, Context, ElementId, Entity, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, MouseUpEvent, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _,
    Window, div, prelude::FluentBuilder as _, px,
};
use loft_protocol::{DecisionKind, HarnessId, RequestId, RuntimeRequest, ThreadId};
use std::collections::HashMap;
use web_time::{Duration, SystemTime};

/// The destination accepted the draft and the original composer is now empty.
pub struct DraftMoved;

impl gpui_kit::EventEmitter<DraftMoved> for ChatView {}

type ProjectPicker = Box<dyn Fn(&ThreadId, &gpui_kit::App) -> AnyElement>;

type ClickHandler = Box<dyn Fn(&gpui_kit::ClickEvent, &mut Window, &mut gpui_kit::App) + 'static>;

/// What the program that shows the chat puts at the start of the chat's top row.
type HeaderStart = Box<dyn Fn(&Palette, &mut gpui_kit::App) -> AnyElement + 'static>;

/// The key context the conversation's shortcuts are bound in.
const CONTEXT: &str = "AgentChat";

/// Preferred height of the phone's model list and settings below the fixed header.
const PICKER_BODY_HEIGHT: f32 = 524.;

/// The room at the sides of the model's pill in a phone's composer.
const MODEL_PILL_PADDING: f32 = 13.;

/// The line under the thread's header, counted in the header's height as the host
/// program's panel headers count theirs.
const HEADER_LINE: gpui_kit::Pixels = px(1.);

/// The room between the turn map's `ticks`: less the more they are, and no more than
/// the conversation's `height` holds, so they never reach over the header or the
/// composer.
fn tick_spacing(ticks: usize, height: f32) -> f32 {
    let spacing: f32 = match ticks {
        0..=40 => 14.,
        41..=80 => 8.,
        _ => 5.,
    };
    spacing.min(height / ticks.max(1) as f32)
}

/// What a phone's keyboard pastes from its own clipboard, an image it offers: the
/// program showing the chat dispatches it to the focused composer, which takes it as
/// it takes a paste (an image is attached).
#[derive(Clone, Debug, PartialEq, gpui_kit::Action)]
#[action(namespace = agent_chat, no_json)]
pub struct PasteContent(pub gpui_kit::ClipboardItem);

/// The window's one view: the selected thread, or why there is none yet.
pub struct ChatView {
    store: Entity<AppStore>,
    /// The composer of each thread shown, kept with what is typed in it.
    composers: HashMap<ThreadId, Entity<TextareaState>>,
    /// The placeholder each composer shows now.
    composer_placeholder: HashMap<ThreadId, String>,
    /// Whether the composer shown held a message at the last render: typing
    /// that changes it redraws, a phone's stop button turning into send.
    draft_shown: bool,
    /// Forms for open questions and plans, by request.
    ask_forms: HashMap<RequestId, Entity<crate::ask::AskForm>>,
    /// Threads whose changes redraw this view.
    observed: HashMap<ThreadId, Subscription>,
    /// Images and files waiting to go with each thread's next message.
    attachments: HashMap<ThreadId, Vec<crate::attachments::PendingImage>>,
    /// Large pastes and threads added as context, waiting as chips to go
    /// with each thread's next message.
    pasted: HashMap<ThreadId, Vec<String>>,
    /// Recalled prompts and the chips they brought back.
    composing: compose::Composing,
    /// The model picker of each thread, with its subscription.
    model_pickers: HashMap<ThreadId, (Entity<crate::model_picker::ModelPicker>, Subscription)>,
    picker_open: bool,
    /// The menu of where the thread shown works, while it is open (`chat/destination.rs`).
    work_in: Option<(Entity<crate::work_in::WorkInPicker>, Subscription)>,
    /// The `/` or `@` completions showing over the composer.
    completion: Option<crate::completion::Completion>,
    /// Bumped on every keystroke, so a late file search is dropped.
    completion_seq: u64,
    /// Waits to save a thread's draft once typing pauses.
    draft_saves: HashMap<ThreadId, gpui_kit::Task<()>>,
    /// Threads whose saved draft was put back in their composer.
    drafts_restored: std::collections::HashSet<ThreadId>,
    /// The turn-map tick being hovered (its peek card shows).
    peek: Option<(ThreadId, usize)>,
    /// Each pane's conversation size (the turn map needs a margin, and fits its height).
    timeline_sizes: HashMap<ThreadId, std::rc::Rc<std::cell::Cell<gpui_kit::Size<gpui_kit::Pixels>>>>,
    /// The left button went down on the conversation and is not up yet: its
    /// scrollbar stays while held, as one dragged to the end would otherwise
    /// go before the drag ends and leave the list sized as at its start.
    timeline_pressed: bool,
    /// The find bar, while open (`chat/find.rs`).
    finding: Option<find::Find>,
    /// The subagents and artifacts of each thread the user has seen (`chat/work.rs`).
    work_seen: HashMap<ThreadId, work::Seen>,
    /// What the Artifacts menu lists while it is open, which is seen once it closes.
    work_shown: Option<(ThreadId, work::Seen)>,
    /// The last thing the store asked to tell the user, and whether it is
    /// an error.
    notice: Option<(String, bool)>,
    /// What a slow action is doing (creating a fork), until it is done.
    progress: Option<String>,
    /// The list of threads or one thread's chat.
    screen: Screen,
    /// Keep the list offset while the conversation replaces it.
    thread_list_scroll: gpui_kit::ScrollHandle,
    /// The list's search box.
    search: Entity<InputState>,
    /// What the program that shows the chat puts at the start of the top row:
    /// a button back to its own screens, say. `None` in a window of the chat's own.
    header_start: Option<HeaderStart>,
    project_picker: Option<ProjectPicker>,
    /// Leave the draft in its original chat until the new project accepts the request.
    draft_source: Option<(gpui_kit::WeakEntity<ChatView>, ThreadId)>,
    /// The title the program that shows the chat gives the list of threads:
    /// the list then has it in its top row, and its search in a row of its own
    /// under it. `None`: the search is the top row.
    title: Option<ChatTitle>,
    /// The phone's global drawer, with IDs only for threads on this chat's machine.
    drawer_dots: Option<Vec<(Option<ThreadId>, crate::active::DotState)>>,
    /// Whether this chat's machine has yet to say which threads the drawer has of it.
    drawer_loading: bool,
    /// How the drop-down of the active threads is open (`chat/active.rs`).
    active_list: active::ActiveList,
    /// How many threads the list shows besides the active ones (`chat/threads.rs`).
    listed: usize,
    /// How many files the listed threads changed (`chat/threads.rs`).
    listed_changes: threads::ListedChanges,
    /// Has those counted again while the list shows.
    _changes_poll: gpui_kit::Task<()>,
    /// Whether the program showing the chat shows the thread switch in its title bar
    /// so the header leaves it out.
    switch_in_title_bar: bool,
    _subs: Vec<Subscription>,
}

/// The size of the chat's title, when the program that shows the chat gives it one.
const CHAT_TITLE_SIZE: gpui_kit::Pixels = px(18.);

/// The title the program that shows the chat gives it.
#[derive(Clone)]
struct ChatTitle {
    text: SharedString,
    /// Whether the chat is a Lead's: its title and crown are golden, and the chat gilded.
    lead: bool,
}

impl ChatTitle {
    /// It in the room its row leaves it, cut short with an ellipsis.
    fn render(self, p: &Palette) -> gpui_kit::Div {
        let text = div().id("chat-title").min_w_0().truncate().text_size(CHAT_TITLE_SIZE).font_weight(FontWeight::SEMIBOLD).child(self.text.clone());
        h_flex()
            .flex_1()
            .min_w_0()
            .gap_3()
            .items_center()
            .when(self.lead, |title| title.text_color(p.lead).child(Icon::new(IconName::Crown).size(CHAT_TITLE_SIZE).flex_none()))
            .child(text.role(gpui_kit::Role::Heading).aria_label(self.text).test_support())
    }
}

/// Ignore brief window switches and consume each absence only once.
fn returned_to_window(away: &mut Option<SystemTime>, active: bool, now: SystemTime) -> bool {
    if !active {
        away.get_or_insert(now);
        return false;
    }
    away.take().is_some_and(|start| now.duration_since(start).unwrap_or_default() >= Duration::from_secs(30))
}

fn disk_full(message: &str) -> bool {
    message.contains("database or disk is full") || message.contains("No space left on device")
}

impl ChatView {
    /// Phones start on the thread list. Desktop shows the selected conversation.
    pub fn new(
        store: Entity<AppStore>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subs = vec![
            cx.observe(&store, |_, _, cx| cx.notify()),
            cx.subscribe_in(&store, window, Self::on_store_event),
        ];
        if store.read(cx).remote().is_some() {
            let mut away = (!window.is_window_active()).then(SystemTime::now);
            subs.push(cx.observe_window_activation(window, move |this, window, cx| {
                if returned_to_window(&mut away, window.is_window_active(), SystemTime::now()) {
                    this.store.read(cx).check_on_return();
                }
            }));
        }
        let phone = crate::layout::Layout::of(cx).is_phone();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search threads"));
        subs.push(cx.subscribe_in(&search, window, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        }));
        let changes_poll = Self::poll_listed_changes(cx);
        Self {
            store,
            composers: HashMap::new(),
            composer_placeholder: HashMap::new(),
            draft_shown: false,
            ask_forms: HashMap::new(),
            observed: HashMap::new(),
            attachments: HashMap::new(),
            pasted: HashMap::new(),
            composing: Default::default(),
            model_pickers: HashMap::new(),
            picker_open: false,
            work_in: None,
            completion: None,
            completion_seq: 0,
            draft_saves: HashMap::new(),
            drafts_restored: Default::default(),
            finding: None,
            timeline_sizes: Default::default(),
            timeline_pressed: false,
            peek: None,
            notice: None,
            work_seen: HashMap::new(),
            work_shown: None,
            progress: None,
            thread_list_scroll: Default::default(),
            screen: match phone {
                true => Screen::Threads,
                false => Screen::Chat,
            },
            search,
            header_start: None,
            project_picker: None,
            draft_source: None,
            title: None,
            drawer_dots: None,
            drawer_loading: false,
            active_list: Default::default(),
            listed: threads::LIST_PAGE,
            listed_changes: Default::default(),
            _changes_poll: changes_poll,
            switch_in_title_bar: false,
            _subs: subs,
        }
    }

    /// The app offers its open projects before the first message.
    pub fn set_project_picker(&mut self, picker: impl Fn(&ThreadId, &gpui_kit::App) -> AnyElement + 'static) {
        self.project_picker = Some(Box::new(picker));
    }

    /// The desktop project switch lives above the panel.
    pub fn move_switch_to_title_bar(&mut self) {
        self.switch_in_title_bar = true;
    }

    /// Put what `start` makes at the start of the top row from now on: the
    /// list's search row and a thread's header.
    pub fn set_header_start(&mut self, start: impl Fn(&Palette, &mut gpui_kit::App) -> AnyElement + 'static) {
        self.header_start = Some(Box::new(start));
    }

    /// What the program that shows the chat puts at the start of the top row,
    /// if it puts anything.
    fn header_start(&self, p: &Palette, cx: &mut gpui_kit::App) -> Option<AnyElement> {
        self.header_start.as_ref().map(|start| start(p, cx))
    }

    /// Title the chat `text` from now on, above the list of threads and in a thread's
    /// header: a phone's names the project whose chat it is, or the computer whose
    /// `lead` it is.
    pub fn set_title(&mut self, text: impl Into<SharedString>, lead: bool) {
        self.title = Some(ChatTitle { text: text.into(), lead });
    }

    /// The colors of the chat: gilded when its title says it is a Lead's.
    fn palette(&self, cx: &gpui_kit::App) -> Palette {
        let p = Palette::of(cx);
        match self.title.as_ref().is_some_and(|title| title.lead) {
            true => p.gilded(),
            false => p,
        }
    }

    fn on_store_event(
        &mut self,
        _: &Entity<AppStore>,
        event: &StoreEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            StoreEvent::ThreadCreated { thread_id } => {
                if let Some((source, id)) = self.draft_source.take()
                    && self.store.read(cx).creation_selected(thread_id)
                {
                    self.move_draft(source, id, thread_id, window, cx);
                }
            }
            StoreEvent::ActiveThreadClosed { .. } => {
                self.active_list.close();
                self.show_threads(cx);
            }
            StoreEvent::Notify { message, error } => {
                self.notice = Some((message.clone(), *error));
                cx.notify();
            }
            StoreEvent::ChatSaved if self.notice.as_ref().is_some_and(|(message, error)| *error && disk_full(message)) => {
                self.notice = None;
                cx.notify();
            }
            StoreEvent::Unsent { thread_id } => self.take_unsent(thread_id, window, cx),
            StoreEvent::FocusComposer { thread_id } => {
                if let Some(composer) = self.composers.get(thread_id) {
                    composer.update(cx, |c, cx| c.focus(window, cx));
                }
            }
            StoreEvent::Progress { message } => {
                self.progress = message.clone();
                cx.notify();
            }
            StoreEvent::EditQueued { thread_id, id } => {
                self.edit_queued(thread_id, *id, window, cx);
            }
            StoreEvent::CommandsUpdated => {
                if let Some(tid) = self.store.read(cx).selected.clone()
                    && let Some(composer) = self.composers.get(&tid).cloned()
                    && gpui_kit::Focusable::focus_handle(composer.read(cx), cx).is_focused(window)
                {
                    let (text, cursor) = {
                        let c = composer.read(cx);
                        (c.value().to_string(), c.cursor())
                    };
                    if matches!(
                        crate::completion::trigger(&text, cursor),
                        Some((crate::completion::Kind::Slash, _, _))
                    ) {
                        self.refresh_completion(&tid, &composer, cx);
                    }
                }
            }
            _ => {}
        }
    }

    fn edit_queued(
        &mut self,
        thread_id: &ThreadId,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(q) = self.store.read(cx).queued(thread_id, id, cx) else {
            return;
        };
        self.store.update(cx, |s, cx| s.dequeue(thread_id, id, cx));
        // Threads it carried as context come back as chips.
        let (text, threads) = crate::thread_ref::split(&q.text);
        self.back_to_composer(thread_id, &text, window, cx);
        if !threads.is_empty() {
            let waiting = self.pasted.entry(thread_id.clone()).or_default();
            for thread in threads {
                let line = thread.to_text();
                if !waiting.contains(&line) {
                    waiting.push(line);
                }
            }
        }
        // Its images are the daemon's by now: read them back.
        let Some(client) = self.store.read(cx).client() else {
            return;
        };
        let thread_id = thread_id.clone();
        cx.spawn(async move |this, cx| {
            let mut images = Vec::new();
            for a in q.attachments {
                let mut data = Vec::new();
                loop {
                    let part = client
                        .request(loft_protocol::Request::ReadPath {
                            path: a.path.clone(),
                            thread_id: None,
                            offset: data.len() as u64,
                        })
                        .await;
                    let Ok(loft_protocol::Response::File { file }) = part else {
                        data.clear();
                        break;
                    };
                    data.extend_from_slice(&file.bytes.0);
                    if !file.truncated || file.bytes.0.is_empty() {
                        break;
                    }
                }
                images.extend(crate::attachments::PendingImage::stored(
                    a.name,
                    std::path::Path::new(&a.path),
                    data,
                ));
            }
            let _ = this.update(cx, |this, cx| this.add_images(&thread_id, images, cx));
        })
        .detach();
    }

    /// Put `text` in a thread's composer, ahead of what is typed there.
    fn back_to_composer(
        &mut self,
        thread_id: &ThreadId,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = self.store.read(cx).threads.get(thread_id).cloned() else {
            return;
        };
        let composer = self.composer_for(&thread, window, cx);
        composer.update(cx, |c, cx| {
            let current = c.value().to_string();
            let text = if current.trim().is_empty() {
                text.to_owned()
            } else {
                format!("{}\n\n{}", text, current.trim_end())
            };
            let end = text.len();
            c.set_value(text, window, cx);
            c.set_selected_range(end..end, cx);
            c.focus(window, cx);
        });
    }

    /// Put messages the host didn't take back into the composer, so
    /// nothing typed is lost.
    fn take_unsent(&mut self, thread_id: &ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(composer) = self.composers.get(thread_id).cloned() else {
            return;
        };
        let unsent = self
            .store
            .update(cx, |s, _| s.unsent.remove(thread_id))
            .unwrap_or_default();
        if unsent.is_empty() {
            return;
        }
        let typed = composer.read(cx).value().to_string();
        let mut parts = Vec::new();
        let mut images = Vec::new();
        for message in unsent {
            if !message.text.is_empty() {
                parts.push(message.text);
            }
            images.extend(message.images);
        }
        if !typed.trim().is_empty() {
            parts.push(typed);
        }
        composer.update(cx, |c, cx| c.set_value(parts.join("\n\n"), window, cx));
        self.add_images(thread_id, images, cx);
    }

    /// Give the keyboard to the composer of the thread shown.
    pub fn focus_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(thread) = self.store.read(cx).selected_thread() {
            let composer = self.composer_for(&thread, window, cx);
            composer.update(cx, |composer, cx| composer.focus(window, cx));
        }
    }

    fn composer_for(
        &mut self,
        thread: &Entity<ThreadState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        let id = thread.read(cx).id.clone();
        if !self.observed.contains_key(&id) {
            let sub = cx.observe(thread, |_, _, cx| cx.notify());
            self.observed.insert(id.clone(), sub);
        }
        let phone = crate::layout::Layout::of(cx).is_phone();
        let placeholder_now = thread
            .read(cx)
            .model
            .as_ref()
            .map(|m| composer_placeholder(&m.thread, phone));
        if let Some(c) = self.composers.get(&id).cloned() {
            // Keep the placeholder in sync: a suggestion came or went, or
            // the agent changed.
            if let Some(text) = placeholder_now
                && self.composer_placeholder.get(&id) != Some(&text)
            {
                c.update(cx, |c, cx| c.set_placeholder(text.clone(), window, cx));
                self.composer_placeholder.insert(id.clone(), text);
            }
            return c;
        }
        let placeholder = placeholder_now.unwrap_or_else(|| placeholder_for(&HarnessId::claude(), phone));
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(if phone { 1 } else { 3 }, 12)
                .submit_on_enter(true)
                .input_action(gpui_kit::TextInputAction::Enter)
                .placeholder(placeholder.clone())
        });
        let thread_id = id.clone();
        let sub =
            cx.subscribe_in(
                &composer,
                window,
                move |this, state, event, window, cx| match event {
                    InputEvent::PressEnter { shift: false, .. } => {
                        this.submit(&thread_id, state, window, cx, false);
                    }
                    InputEvent::Change => {
                        // (A prompt recalled with ↑ is not being typed:
                        // nothing to complete, and ↑↓ stay recall's.)
                        if !this.shows_recalled(&thread_id, state, cx) {
                            this.refresh_completion(&thread_id, state, cx);
                        }
                        this.queue_draft_save(&thread_id, state, cx);
                        if this.has_draft(&thread_id, state, cx) != this.draft_shown {
                            cx.notify();
                        }
                    }
                    InputEvent::Blur if this.completion.take().is_some() => cx.notify(),
                    _ => {}
                },
            );
        self._subs.push(sub);
        composer.update(cx, |c, cx| c.focus(window, cx));
        self.composer_placeholder.insert(id.clone(), placeholder);
        self.composers.insert(id, composer.clone());
        composer
    }

    fn steer_or_approve(
        &mut self,
        thread_id: &ThreadId,
        composer: &Entity<TextareaState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.has_draft(thread_id, composer, cx) && self.open_request(cx).is_some() {
            self.answer(DecisionKind::AllowOnce, cx);
            return;
        }
        self.submit(thread_id, composer, window, cx, true);
    }

    /// Whether `thread_id`'s `composer` holds a message to send: text, images
    /// or pasted blocks.
    fn has_draft(&self, thread_id: &ThreadId, composer: &Entity<TextareaState>, cx: &gpui_kit::App) -> bool {
        !composer.read(cx).value().trim().is_empty()
            || self.attachments.get(thread_id).is_some_and(|a| !a.is_empty())
            || self.pasted.get(thread_id).is_some_and(|p| !p.is_empty())
    }

    /// Send what's typed. While the agent works it waits in the queue, or
    /// with `steer` goes into the running turn now.
    fn submit(
        &mut self,
        thread_id: &ThreadId,
        composer: &Entity<TextareaState>,
        window: &mut Window,
        cx: &mut Context<Self>,
        steer: bool,
    ) {
        let typed = composer.read(cx).value().trim().to_owned();
        let has_images = self
            .attachments
            .get(thread_id)
            .is_some_and(|a| !a.is_empty());
        let pasted = self.pasted.get(thread_id).cloned().unwrap_or_default();
        // Reports shown as cards, not sent: Claude's `/context` and
        // `/usage`, Codex's `/status`.
        let harness = self
            .store
            .read(cx)
            .workspace
            .threads
            .iter()
            .find(|t| &t.id == thread_id)
            .map(|t| t.harness.as_str().to_owned())
            .unwrap_or_default();
        let report = {
            use loft_protocol::{AgentInfoKind, HarnessId};
            match (harness.as_str(), typed.as_str()) {
                (HarnessId::CLAUDE | HarnessId::KIRO, "/context") => Some(AgentInfoKind::Context),
                (HarnessId::CLAUDE, "/usage" | "/cost") => Some(AgentInfoKind::Usage),
                (HarnessId::CODEX, "/status" | "/usage") => Some(AgentInfoKind::Status),
                (HarnessId::ANTIGRAVITY, "/usage") => Some(AgentInfoKind::Usage),
                _ => None,
            }
        };
        if !has_images && pasted.is_empty() && typed == "/reconnect" {
            composer.update(cx, |c, cx| c.set_value("", window, cx));
            self.store.update(cx, |store, cx| store.reconnect_agent(thread_id.clone(), cx));
            return;
        }
        if pasted.is_empty() && typed == "/model" {
            composer.update(cx, |c, cx| c.set_value("", window, cx));
            self.open_model_picker(thread_id, window, cx);
            return;
        }
        if let Some(kind) = report.filter(|_| pasted.is_empty())
            && let Some(thread) = self.store.read(cx).threads.get(thread_id).cloned()
        {
            composer.update(cx, |c, cx| c.set_value("", window, cx));
            let client = self.store.read(cx).client();
            thread.update(cx, |t, cx| t.add_card(kind, client, cx));
            return;
        }
        if typed.is_empty() && !has_images && pasted.is_empty() {
            return;
        }
        self.pasted.remove(thread_id);
        let images = self.attachments.remove(thread_id).unwrap_or_default();
        // Pasted blocks follow what was typed.
        let mut parts = Vec::new();
        if !typed.is_empty() {
            parts.push(typed);
        }
        parts.extend(pasted.into_iter().map(|p| p.trim_end().to_owned()));
        let text = parts.join("\n\n");
        composer.update(cx, |c, cx| c.set_value("", window, cx));
        let message = crate::store::Outgoing::new(text, images);
        let id = thread_id.clone();
        if self.is_running(thread_id, cx) {
            self.store.update(cx, |store, cx| {
                if steer {
                    store.steer(id, message, cx);
                } else {
                    // The daemon sends it when the current turn completes.
                    store.enqueue(id, message, cx);
                }
            });
        } else {
            self.store.update(cx, |store, cx| {
                store.send_outgoing(id, message, cx);
            });
        }
    }

    /// The picker for `thread_id`, made on first use and remade when the
    /// selected thread changes.
    fn model_picker_for(
        &mut self,
        thread_id: &ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<crate::model_picker::ModelPicker> {
        if let Some((picker, _)) = self.model_pickers.get(thread_id) {
            return picker.clone();
        }
        let store = self.store.clone();
        let id = thread_id.clone();
        let picker = cx.new(|cx| crate::model_picker::ModelPicker::new(store, id, window, cx));
        let sub = cx.subscribe_in(&picker, window, |this, _, event, window, cx| match event {
            crate::model_picker::PickerEvent::Close => {
                if crate::layout::Layout::of(cx).is_phone() {
                    code_code_touch_kit::close_bottom_sheet(window, cx);
                }
                this.picker_open = false;
                if let Some(id) = this.store.read(cx).selected.clone()
                    && let Some(composer) = this.composers.get(&id)
                {
                    composer.update(cx, |c, cx| c.focus(window, cx));
                }
                cx.notify();
            }
        });
        self.model_pickers
            .insert(thread_id.clone(), (picker.clone(), sub));
        picker
    }

    /// Open the picker of `thread_id`'s agent, model and settings, as its chip
    /// in the composer does: in a sheet on a phone, else over the composer.
    fn open_model_picker(&mut self, thread_id: &ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        let picker = self.model_picker_for(thread_id, window, cx);
        if Palette::of(cx).phone {
            self.open_picker_sheet(&picker, window, cx);
            return;
        }
        picker.update(cx, |picker, cx| picker.reset(window, cx));
        self.picker_open = true;
        cx.notify();
    }

    /// Show `picker` in a sheet that rises from the bottom of a phone's screen,
    /// rather than in a popover over the composer.
    fn open_picker_sheet(
        &mut self,
        picker: &Entity<crate::model_picker::ModelPicker>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.picker_open = true;
        picker.update(cx, |picker, cx| picker.reset(window, cx));
        let (picker, view) = (picker.clone(), cx.entity().downgrade());
        code_code_touch_kit::bottom_sheet(window, cx, move |cx| {
            let _ = view.update(cx, |this, cx| {
                this.picker_open = false;
                cx.notify();
            });
        }, move |_, cx| {
            let title = picker.update(cx, |picker, cx| picker.sheet_title(cx));
            (title, px(PICKER_BODY_HEIGHT), picker.clone())
        });
        cx.notify();
    }

    /// Composer chip showing the agent, model and effort; opens the picker.
    #[allow(clippy::too_many_arguments)]
    fn model_picker_button(
        &mut self,
        thread_id: &ThreadId,
        harness: &HarnessId,
        model_name: String,
        effort_name: Option<String>,
        mode: Option<loft_protocol::PermissionMode>,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use gpui_kit::component::button::{Button, ButtonVariants as _};
        use gpui_kit::component::popover::Popover;
        let picker = self.model_picker_for(thread_id, window, cx);
        if p.phone {
            let name = phone_model_name(&model_name);
            let label = match effort_name {
                Some(effort) => format!("{name} {effort}"),
                None => name.to_owned(),
            };
            let pill = h_flex()
                .id("model-picker")
                .flex_shrink_1()
                .min_w_0()
                .h(p.composer_button)
                .px(px(MODEL_PILL_PADDING))
                .gap(px(5.))
                .rounded_full()
                .bg(p.foreground.opacity(0.09))
                .text_size(px(15.))
                .text_color(p.foreground)
                .cursor_pointer()
                .child(div().min_w_0().truncate().child(label))
                .child(Icon::new(IconName::ChevronDown).size(px(15.)))
                .claims_press()
                .on_click(cx.listener({
                    let thread_id = thread_id.clone();
                    move |this, _, window, cx| this.open_model_picker(&thread_id, window, cx)
                }))
                .test_support();
            return gpui_kit_material::components::Ripple::new("model-picker-ripple", pill)
                .round()
                .ink(p.foreground.into())
                .into_any_element();
        }
        let focus = picker.read(cx).search_focus(cx);
        let open = self.picker_open;
        let trigger = Button::new("model-picker")
            .cursor_pointer()
            .custom(p.ghost)
            .xsmall()
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .children(crate::brand::agent_logo(harness.as_str(), px(13.), p))
                    .child(div().text_color(p.foreground).child(model_name))
                    .when_some(effort_name, |d, effort| {
                        d.child(div().text_color(p.faint_foreground).child("·"))
                            .child(div().text_color(p.muted_foreground).child(effort))
                    })
                    // The permission mode, when one is chosen.
                    .when(mode.is_some(), |d| {
                        let full = mode == Some(loft_protocol::PermissionMode::FullAccess);
                        d.child(div().text_color(p.faint_foreground).child("·"))
                            .child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    .text_color(if full { p.warning } else { p.muted_foreground })
                                    .child(Icon::new(crate::model_picker::mode_icon(mode)).xsmall())
                                    .child(crate::model_picker::mode_short(mode)),
                            )
                    })
                    .child(
                        Icon::new(if open {
                            IconName::ChevronUp
                        } else {
                            IconName::ChevronDown
                        })
                        .xsmall()
                        .text_color(p.faint_foreground),
                    ),
            );
        Popover::new("model-picker-popover")
            .anchor(gpui_kit::Anchor::BottomLeft)
            .offset(px(8.))
            .p_0()
            .open(open)
            .track_focus(&focus)
            .on_open_change(cx.listener({
                let picker = picker.clone();
                move |this, open: &bool, window, cx| {
                    this.picker_open = *open;
                    if *open {
                        picker.update(cx, |p, cx| p.reset(window, cx));
                    }
                    cx.notify();
                }
            }))
            .trigger(trigger)
            .content(move |_, _, _| picker.clone())
            .into_any_element()
    }

    /// A small ring by the model chip, filled as far as the agent's context
    /// is; it opens the thread's numbers (context, tokens used, cost) and
    /// the compact-when-idle switch. Nothing until a turn has reported any.
    fn context_button(
        &self,
        thread_id: &ThreadId,
        harness: &HarnessId,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        use gpui_kit::component::Disableable as _;
        use gpui_kit::component::button::{Button, ButtonVariants as _};
        use gpui_kit::component::popover::Popover;
        let store = self.store.clone();
        let id = thread_id.clone();
        let stats = thread_stats(&store, &id, cx)?;
        let fraction = stats.fraction();
        let tip = match (fraction, stats.context) {
            (Some(f), _) => format!("Context {}% full", (f * 100.).round() as i64),
            (None, Some(c)) => format!("Context {} tokens", short_tokens(c.tokens)),
            (None, None) => format!("{} tokens used", short_tokens(stats.total())),
        };
        let trigger = Button::new("context-ring")
            .cursor_pointer()
            .custom(p.ghost)
            .xsmall()
            .compact()
            .tooltip(tip)
            .child(context_ring(
                fraction.unwrap_or(0.),
                context_color(fraction, p),
                p.faint_foreground.opacity(0.45),
            ));
        let agent = harness_name(harness);
        let compacts = crate::model_picker::can_compact(harness);
        Some(
            Popover::new("context-popover")
                .anchor(gpui_kit::Anchor::BottomLeft)
                .offset(px(8.))
                .p_0()
                .trigger(trigger)
                .content(move |_, _, cx| {
                    let p = Palette::of(cx);
                    let stats = thread_stats(&store, &id, cx).unwrap_or_default();
                    let fraction = stats.fraction();
                    let color = context_color(fraction, &p);
                    let numbers = match (stats.context, fraction) {
                        (Some(c), Some(f)) => format!(
                            "{}% · {} / {}",
                            (f * 100.).round() as i64,
                            short_tokens(c.tokens),
                            short_tokens(c.window.unwrap_or_default())
                        ),
                        (Some(c), None) => format!("{} tokens", short_tokens(c.tokens)),
                        (None, _) => "Not reported yet".into(),
                    };
                    let row = |label: &'static str, value: String, p: &Palette| {
                        h_flex()
                            .items_center()
                            .text_xs()
                            .child(div().flex_1().text_color(p.muted_foreground).child(label))
                            .child(div().text_color(p.foreground).child(value))
                    };
                    let total = stats.total();
                    let split = [
                        (stats.input, "input"),
                        (stats.cache_read, "cached"),
                        (stats.cache_write, "cache write"),
                        (stats.output, "output"),
                    ]
                    .iter()
                    .filter(|(n, _)| *n > 0)
                    .map(|(n, what)| format!("{} {what}", short_tokens(*n)))
                    .collect::<Vec<_>>()
                    .join(" · ");
                    v_flex()
                        .w(px(340.))
                        .rounded(px(12.))
                        .overflow_hidden()
                        .child(
                            v_flex()
                                .gap_2()
                                .px_3()
                                .py_2p5()
                                .child(
                                    h_flex()
                                        .items_center()
                                        .text_sm()
                                        .child(
                                            div()
                                                .flex_1()
                                                .font_weight(FontWeight::MEDIUM)
                                                .child("Context window"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(p.muted_foreground)
                                                .child(numbers),
                                        ),
                                )
                                .when_some(fraction, |d, f| {
                                    d.child(
                                        div().h(px(6.)).w_full().rounded_full().bg(p.muted).child(
                                            div()
                                                .h_full()
                                                .rounded_full()
                                                .w(gpui_kit::relative(f.clamp(0., 1.)))
                                                .bg(color),
                                        ),
                                    )
                                })
                                .when(compacts, |d| {
                                    let busy = store
                                        .read(cx)
                                        .threads
                                        .get(&id)
                                        .and_then(|t| t.read(cx).model.as_ref())
                                        .is_some_and(|m| {
                                            m.thread.status != loft_protocol::ThreadStatus::Idle
                                        });
                                    let (store, id) = (store.clone(), id.clone());
                                    let popover = cx.entity().downgrade();
                                    d.child(
                                        h_flex()
                                            .gap_3()
                                            .items_center()
                                            .child(
                                                // Wraps, so the button
                                                // beside it keeps its room.
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_xs()
                                                    .text_color(p.muted_foreground)
                                                    .child(format!(
                                                        "{agent} also compacts by itself when the context fills up."
                                                    )),
                                            )
                                            .child(
                                                Button::new("context-compact-now")
                                                    .flex_none()
                                                    .cursor_pointer()
                                                    .outline()
                                                    .xsmall()
                                                    .icon(IconName::FoldVertical)
                                                    .label("Compact now")
                                                    .disabled(busy)
                                                    .tooltip(if busy {
                                                        "Waits for the running turn to end"
                                                    } else {
                                                        "Summarize the conversation so far (/compact)"
                                                    })
                                                    .on_click(move |_, window, cx| {
                                                        let id = id.clone();
                                                        store.update(cx, |s, cx| {
                                                            s.send_message(
                                                                id,
                                                                "/compact".into(),
                                                                Vec::new(),
                                                                cx,
                                                            )
                                                        });
                                                        // Done here: close the popover.
                                                        let _ = popover.update(cx, |s, cx| {
                                                            s.dismiss(window, cx)
                                                        });
                                                    }),
                                            ),
                                    )
                                }),
                        )
                        // What the thread has cost so far.
                        .when(total > 0 || stats.cost.is_some(), |d| {
                            d.child(
                                v_flex()
                                    .gap_1()
                                    .px_3()
                                    .py_2()
                                    .border_t_1()
                                    .border_color(p.border)
                                    .when(total > 0, |d| {
                                        d.child(row(
                                            "Tokens used in this thread",
                                            short_tokens(total),
                                            &p,
                                        ))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(p.faint_foreground)
                                                .child(split),
                                        )
                                    })
                                    .when_some(stats.cost, |d, cost| {
                                        d.child(row(
                                            if stats.estimated {
                                                "Cost (API estimate)"
                                            } else {
                                                "Cost"
                                            },
                                            format_cost(cost),
                                            &p,
                                        ))
                                    })
                            )
                        })
                })
                .into_any_element(),
        )
    }

    /// Chips for large pastes waiting in the composer.
    fn paste_chips(
        &self,
        thread_id: &ThreadId,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pasted = self.pasted.get(thread_id).filter(|v| !v.is_empty())?;
        let mut row = h_flex().gap_2().flex_wrap().px_2().pt_2();
        for (ix, text) in pasted.iter().enumerate() {
            // Another thread, added as context: its own chip.
            if let Some(thread) = crate::thread_ref::parse(text) {
                row = row.child(self.thread_chip(thread_id, ix, &thread, p, cx));
                continue;
            }
            let lines = text.lines().count();
            let preview: String = text
                .lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("")
                .trim()
                .chars()
                .take(40)
                .collect();
            let (open_text, tid) = (text.clone(), thread_id.clone());
            row =
                row.child(
                    h_flex()
                        .id(SharedString::from(format!("paste-{ix}")))
                        .gap_2()
                        .items_center()
                        .max_w(px(320.))
                        .pl_2()
                        .pr_1()
                        .py_1()
                        .rounded(px(9.))
                        .border_1()
                        .border_color(p.border)
                        .bg(p.muted)
                        .cursor_pointer()
                        .hover(|d| d.bg(p.hover))
                        .child(Icon::new(IconName::FileText).small().text_color(p.accent))
                        .child(
                            v_flex()
                                .min_w_0()
                                .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(
                                    format!(
                                        "Pasted text · {lines} line{} · {}",
                                        if lines == 1 { "" } else { "s" },
                                        human_bytes(text.len())
                                    ),
                                ))
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(p.faint_foreground)
                                        .child(preview),
                                ),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("paste-remove-{ix}")))
                                .cursor_pointer()
                                .p(px(3.))
                                .rounded(px(5.))
                                .text_color(p.muted_foreground)
                                .hover(|d| d.bg(p.selected).text_color(p.foreground))
                                .child(Icon::new(IconName::X).xsmall())
                                .claims_press()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(list) = this.pasted.get_mut(&tid)
                                        && ix < list.len()
                                    {
                                        list.remove(ix);
                                    }
                                    cx.notify();
                                })),
                        )
                        .on_click(move |_, window, cx| show_pasted(open_text.clone(), window, cx)),
                );
        }
        Some(row.into_any_element())
    }

    /// ⌘V (or Edit ▸ Paste) in a thread's composer. Images become
    /// attachments and big text a chip; other text is left to the textarea.
    ///
    /// In a browser no key gets here (⌘V and Ctrl+V are the browser's own
    /// paste, `browser_paste`), only the context menu's Paste. The clipboard
    /// can only be read asynchronously there, and the textarea's own
    /// fallback read keeps just the text, so the read is ours: it must start
    /// now, inside the click that allowed it.
    fn paste_in_composer(&mut self, id: &ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(item) = cx.read_from_clipboard() {
            if self.take_paste(id, &item, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if !crate::host::IS_WEB {
            return;
        }
        cx.stop_propagation();
        let Some(composer) = self.composers.get(id).cloned() else {
            return;
        };
        let read = cx.read_from_clipboard_async();
        let id = id.clone();
        cx.spawn_in(window, async move |this, cx| {
            let item = match read.await {
                Ok(Some(item)) => item,
                Ok(None) => return,
                Err(err) => {
                    tracing::warn!("couldn't read the clipboard to paste: {err}");
                    return;
                }
            };
            this.update_in(cx, |this, window, cx| {
                if this.take_paste(&id, &item, cx) {
                    return;
                }
                let Some(text) = item.text().filter(|t| !t.is_empty()) else {
                    return;
                };
                // As the textarea's own paste: not into a composer left
                // while the browser asked for permission.
                composer.update(cx, |c, cx| {
                    if gpui_kit::Focusable::focus_handle(c, cx).is_focused(window) {
                        c.replace(text, window, cx);
                    }
                });
            })
            .ok();
        })
        .detach();
    }

    /// Takes a paste the textarea shouldn't get: images (attached) or a big
    /// block of text (a chip). Whether it did.
    fn take_paste(
        &mut self,
        id: &ThreadId,
        item: &gpui_kit::ClipboardItem,
        cx: &mut Context<Self>,
    ) -> bool {
        let images = crate::attachments::from_clipboard(item);
        if !images.is_empty() {
            self.add_images(id, images, cx);
            return true;
        }
        if let Some(text) = item.text()
            && is_large_paste(&text)
        {
            // A chip, not a wall of text.
            self.pasted.entry(id.clone()).or_default().push(text);
            cx.notify();
            return true;
        }
        false
    }

    fn add_images(
        &mut self,
        thread_id: &ThreadId,
        images: Vec<crate::attachments::PendingImage>,
        cx: &mut Context<Self>,
    ) {
        let list = self.attachments.entry(thread_id.clone()).or_default();
        let room = crate::attachments::MAX_IMAGES.saturating_sub(list.len());
        list.extend(images.into_iter().take(room));
        cx.notify();
    }

    /// Attach dropped or picked files (images, PDFs, any file), read off-thread.
    fn attach_paths(
        &mut self,
        thread_id: ThreadId,
        paths: Vec<std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let images = cx
                .background_executor()
                .spawn(async move { crate::attachments::read_paths(&paths) })
                .await;
            let _ = this.update(cx, |this, cx| this.add_images(&thread_id, images, cx));
        })
        .detach();
    }

    fn pick_images(&mut self, thread_id: ThreadId, cx: &mut Context<Self>) {
        #[cfg(target_arch = "wasm32")]
        {
            cx.spawn(async move |this, cx| {
                let images = crate::attachments::pick_images_web().await;
                if !images.is_empty() {
                    let _ = this.update(cx, |this, cx| this.add_images(&thread_id, images, cx));
                }
            })
            .detach();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let rx = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
                files: true,
                directories: false,
                multiple: true,
                prompt: Some("Attach".into()),
            });
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(Some(paths))) = rx.await {
                    let _ = this.update(cx, |this, cx| this.attach_paths(thread_id, paths, cx));
                }
            })
            .detach();
        }
    }

    /// Recompute the `/` or `@` completion for the composer's cursor.
    fn refresh_completion(
        &mut self,
        thread_id: &ThreadId,
        composer: &Entity<TextareaState>,
        cx: &mut Context<Self>,
    ) {
        use crate::completion::{
            Completion, Kind, MAX_ITEMS, bare_commands, match_commands, trigger,
        };
        let (text, cursor) = {
            let c = composer.read(cx);
            (c.value().to_string(), c.cursor())
        };
        self.completion_seq += 1;
        let Some((kind, token, query)) = trigger(&text, cursor) else {
            if self.completion.take().is_some() {
                cx.notify();
            }
            return;
        };
        let previous = self
            .completion
            .as_ref()
            .filter(|c| c.kind == kind)
            .map(|c| c.selected)
            .unwrap_or(0);
        let scroll = self
            .completion
            .as_ref()
            .filter(|c| c.kind == kind)
            .map(|c| c.scroll.clone())
            .unwrap_or_default();
        match kind {
            Kind::Slash => {
                // This thread's commands, else another of its harness's.
                let store = self.store.read(cx);
                let thread = store.workspace.threads.iter().find(|t| &t.id == thread_id);
                let has = |t: &&loft_protocol::Thread| {
                    !t.command_info.is_empty() || !t.slash_commands.is_empty()
                };
                let asked = thread.and_then(|t| {
                    store
                        .commands
                        .get(&(t.harness.as_str().to_owned(), t.cwd.clone()))
                        .cloned()
                        .flatten()
                        .filter(|l| !l.is_empty())
                });
                let mut commands = thread
                    .filter(has)
                    .map(|t| {
                        if t.command_info.is_empty() {
                            bare_commands(&t.slash_commands)
                        } else {
                            t.command_info.clone()
                        }
                    })
                    .or(asked)
                    .or_else(|| {
                        let harness = &thread?.harness;
                        store
                            .workspace
                            .threads
                            .iter()
                            .find(|t| &t.harness == harness && has(t))
                            .map(|t| {
                                if t.command_info.is_empty() {
                                    bare_commands(&t.slash_commands)
                                } else {
                                    t.command_info.clone()
                                }
                            })
                    })
                    .unwrap_or_else(|| match thread.map(|t| t.harness.as_str()) {
                        // Known before Codex answers.
                        Some(loft_protocol::HarnessId::CODEX) => {
                            loft_protocol::codex_builtin_commands()
                        }
                        _ => Vec::new(),
                    });
                for cmd in loft_protocol::app_builtin_commands() {
                    if !commands.iter().any(|c| c.name == cmd.name) {
                        commands.push(cmd);
                    }
                }
                let info = match_commands(&commands, &query);
                let items: Vec<String> = info.iter().map(|c| c.name.clone()).collect();
                // Keep the chosen row in view (a new list starts at the top).
                if !items.is_empty() {
                    scroll.scroll_to_item(previous.min(items.len() - 1));
                }
                self.completion = (!items.is_empty()).then(|| Completion {
                    thread_id: thread_id.clone(),
                    kind,
                    token,
                    selected: previous.min(items.len() - 1),
                    items,
                    info,
                    threads: Vec::new(),
                    scroll,
                });
                cx.notify();
            }
            Kind::File => {
                let Some(client) = self.store.read(cx).client() else {
                    return;
                };
                let seq = self.completion_seq;
                // Other threads by title, listed after the files.
                let threads = self.matching_threads(thread_id, &query, cx);
                let body = loft_protocol::Request::FindFiles {
                    root: loft_protocol::FsRoot::Thread(thread_id.clone()),
                    query,
                    limit: MAX_ITEMS as u32,
                };
                let thread_id = thread_id.clone();
                cx.spawn(async move |this, cx| {
                    let result = client.request(body).await;
                    let _ = this.update(cx, |this, cx| {
                        // A newer keystroke already moved on.
                        if this.completion_seq != seq {
                            return;
                        }
                        let items = match result {
                            Ok(loft_protocol::Response::Paths { paths }) => paths,
                            _ => Vec::new(),
                        };
                        let rows = items.len() + threads.len();
                        this.completion = (rows > 0).then(|| Completion {
                            thread_id,
                            kind,
                            token,
                            selected: previous.min(rows.saturating_sub(1)),
                            items,
                            info: Vec::new(),
                            threads,
                            scroll,
                        });
                        if let Some(completion) = &this.completion {
                            completion.scroll_to_selected();
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }
    }

    /// Replace the token with the chosen completion.
    fn accept_completion(
        &mut self,
        ix: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut c) = self.completion.take() else {
            return;
        };
        if let Some(ix) = ix {
            c.selected = ix;
        }
        // A thread: what was typed for it goes, and it waits as a chip.
        if let Some(thread) = c.picked_thread().cloned() {
            if let Some(composer) = self.composers.get(&c.thread_id).cloned() {
                composer.update(cx, |state, cx| {
                    state.set_selected_range(c.token.clone(), cx);
                    state.replace("", window, cx);
                    state.focus(window, cx);
                });
            }
            self.add_thread_ref(&c.thread_id, thread, cx);
            return;
        }
        let (Some(text), Some(composer)) =
            (c.insertion(), self.composers.get(&c.thread_id).cloned())
        else {
            return;
        };
        composer.update(cx, |state, cx| {
            state.set_selected_range(c.token.clone(), cx);
            state.replace(text, window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    /// Save the composer's text as the thread's draft once typing pauses.
    fn queue_draft_save(
        &mut self,
        thread_id: &ThreadId,
        composer: &Entity<TextareaState>,
        cx: &mut Context<Self>,
    ) {
        let id = thread_id.clone();
        let composer = composer.downgrade();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(400))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.draft_saves.remove(&id);
                let Some(composer) = composer.upgrade() else {
                    return;
                };
                let text = composer.read(cx).value().to_string();
                let saved = this
                    .store
                    .read(cx)
                    .workspace
                    .threads
                    .iter()
                    .find(|t| t.id == id)
                    .and_then(|t| t.draft.clone())
                    .unwrap_or_default();
                if text.trim() != saved.trim() {
                    this.store
                        .update(cx, |s, cx| s.set_draft(id.clone(), text, cx));
                }
            });
        });
        // Replacing the task cancels the previous wait.
        self.draft_saves.insert(thread_id.clone(), task);
    }

    /// The thread at a glance: a tick per message you sent, down the left
    /// edge. Hover one to peek at it and its reply; click to go there.
    fn turn_map(
        &self,
        thread: &Entity<ThreadState>,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = thread.read(cx);
        let model = state.model.as_ref()?;
        let tid = state.id.clone();
        let items = &model.items;
        // A tick per message you sent: first those of the turns not here yet
        // (a long thread's outline), then each one's row and item.
        let first = model.first_ordinal();
        let mut marks: Vec<TurnMark> = model
            .outline
            .iter()
            .enumerate()
            .filter(|(_, o)| first.is_none_or(|first| o.message.ordinal < first))
            .map(|(outline, o)| TurnMark::Earlier {
                outline,
                id: o.message.id.clone(),
            })
            .collect();
        let earlier = marks.len();
        marks.extend(
            state
                .rows
                .iter()
                .enumerate()
                .filter_map(|(row_ix, row)| match row {
                    crate::store::Row::Item(i)
                        if matches!(
                            items[*i].body,
                            loft_protocol::ItemBody::UserMessage { .. }
                        ) =>
                    {
                        Some(TurnMark::Row {
                            row: row_ix,
                            item: *i,
                        })
                    }
                    _ => None,
                }),
        );
        if marks.len() < 2 {
            return None;
        }
        // Only in the margin beside the text, never over it: rows keep at
        // least 24 pt clear, so a narrow pane gets a slimmer rail.
        let size = self.timeline_sizes.get(&tid).map(|size| size.get()).unwrap_or_default();
        let (width, height) = (f32::from(size.width), f32::from(size.height));
        let content = f32::from(p.content_width).min(width);
        let margin = (width - content) / 2. + 24.;
        if width <= 0. || margin < 20. {
            return None;
        }
        let compact = margin < 40.;
        let (inset, long, mid, short) = if compact {
            (4., 15., 12., 7.)
        } else {
            (12., 20., 16., 10.)
        };
        // Lit: the messages on screen; with none in view (deep in a long
        // reply), the last one scrolled past.
        let visible = state.visible_messages.borrow().clone();
        let lit: Vec<usize> = if visible.is_empty() {
            let top = state.scroller.read(cx).logical_scroll_top().item_ix;
            vec![
                marks
                    .iter()
                    .rposition(|m| matches!(m, TurnMark::Row { row, .. } if *row <= top))
                    .unwrap_or(earlier),
            ]
        } else {
            marks
                .iter()
                .enumerate()
                .filter(|(_, m)| matches!(m, TurnMark::Row { row, .. } if visible.contains(row)))
                .map(|(ix, _)| ix)
                .collect()
        };
        let spacing = tick_spacing(marks.len(), height);
        let scroller = state.scroller.clone();
        let mut rail = v_flex()
            .w(px(if compact { 22. } else { 34. }))
            .items_start();
        // The card's words are made for the tick under the pointer alone:
        // they take a walk through the thread's items, and this runs for
        // every tick on every paint.
        let peeked = self
            .peek
            .as_ref()
            .filter(|(thread, _)| *thread == tid)
            .and_then(|(_, ix)| {
                let peek = match marks.get(*ix)? {
                    TurnMark::Row { item, .. } => turn_peek(items, *item),
                    TurnMark::Earlier { outline, .. } => {
                        let o = model.outline.get(*outline)?;
                        peek_text(&o.message, Some(o.reply.as_str()).filter(|r| !r.is_empty()))
                    }
                };
                Some((*ix, peek))
            });
        for (ix, mark) in marks.into_iter().enumerate() {
            let peek = peeked.as_ref().filter(|(peeked, _)| *peeked == ix);
            let hovered = peek.is_some();
            let is_current = lit.contains(&ix);
            let scroller = scroller.clone();
            let card = peek.map(|(_, (title, reply))| {
                let (title, reply) = (title.clone(), reply.clone());
                v_flex()
                    .absolute()
                    .left(px(if compact { 26. } else { 38. }))
                    .top(px(-24.))
                    .w(px(320.))
                    .gap_1()
                    .px_3()
                    .py_2p5()
                    .rounded(px(12.))
                    .bg(p.elevated)
                    .border_1()
                    .border_color(p.border)
                    .shadow_lg()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.foreground)
                            .truncate()
                            .child(title),
                    )
                    .when(!reply.is_empty(), |d| {
                        d.child(
                            div()
                                .text_sm()
                                .text_color(p.muted_foreground)
                                .line_clamp(3)
                                .child(reply),
                        )
                    })
            });
            rail = rail.child(
                h_flex()
                    .id(SharedString::from(format!("turn-mark-{ix}")))
                    .relative()
                    .w_full()
                    .h(px(spacing))
                    .pl(px(inset))
                    .items_center()
                    .cursor_pointer()
                    .child(
                        div()
                            .h(px(2.))
                            .rounded(px(1.))
                            .w(px(if is_current {
                                long
                            } else if hovered {
                                mid
                            } else {
                                short
                            }))
                            .bg(if is_current || hovered {
                                p.foreground.opacity(0.85)
                            } else {
                                p.muted_foreground.opacity(0.45)
                            }),
                    )
                    .children(card)
                    .on_hover(cx.listener({
                        let peek_id = tid.clone();
                        move |this, on: &bool, _, cx| {
                            if *on {
                                this.peek = Some((peek_id.clone(), ix));
                            } else if this.peek.as_ref() == Some(&(peek_id.clone(), ix)) {
                                this.peek = None;
                            }
                            cx.notify();
                        }
                    }))
                    .on_click({
                        let thread = thread.clone();
                        move |_, _, cx| match &mark {
                            TurnMark::Row { row, .. } => {
                                scroller.update(cx, |s, cx| {
                                    s.scroll_to_item(*row, cx);
                                });
                            }
                            // Not here yet: the turns come in until it is,
                            // and it is shown.
                            TurnMark::Earlier { id, .. } => {
                                thread.update(cx, |t, cx| t.reveal(id.clone(), cx));
                            }
                        }
                    }),
            );
        }
        Some(
            v_flex()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .justify_center()
                .child(rail)
                .into_any_element(),
        )
    }

    fn is_running(&self, thread_id: &ThreadId, cx: &gpui_kit::App) -> bool {
        self.store
            .read(cx)
            .threads
            .get(thread_id)
            .and_then(|t| {
                t.read(cx)
                    .model
                    .as_ref()
                    .map(|m| m.running_turn().is_some())
            })
            .unwrap_or(false)
    }

    /// The oldest open approval in the selected thread.
    fn open_request(&self, cx: &gpui_kit::App) -> Option<RuntimeRequest> {
        let store = self.store.read(cx);
        let id = store.selected.as_ref()?;
        let thread = store.threads.get(id)?.read(cx);
        thread
            .model
            .as_ref()?
            .open_requests()
            .min_by_key(|r| r.opened_at_ms)
            .cloned()
    }

    /// The forms for `thread`'s open questions and plans, made as they
    /// open; forms whose request closed are dropped.
    fn ask_forms_for(
        &mut self,
        thread: &Entity<ThreadState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Entity<crate::ask::AskForm>> {
        let (open, agent) = {
            let state = thread.read(cx);
            let Some(model) = state.model.as_ref() else {
                return Vec::new();
            };
            let open: Vec<RuntimeRequest> = model
                .open_requests()
                .filter(|r| crate::ask::is_form(r))
                .cloned()
                .collect();
            (open, harness_name(&model.thread.harness))
        };
        // Drop forms whose request is no longer open anywhere.
        let store = self.store.read(cx);
        self.ask_forms.retain(|id, form| {
            let thread_id = &form.read(cx).request.thread_id;
            store
                .threads
                .get(thread_id)
                .and_then(|t| t.read(cx).model.as_ref())
                .is_some_and(|m| m.open_requests().any(|r| &r.id == id))
        });
        let mut forms = Vec::new();
        for req in open {
            let form = match self.ask_forms.get(&req.id) {
                Some(f) => f.clone(),
                None => {
                    let store = self.store.clone();
                    let id = req.id.clone();
                    let f = cx.new(|cx| crate::ask::AskForm::new(req, store, agent, window, cx));
                    self.ask_forms.insert(id, f.clone());
                    f
                }
            };
            forms.push(form);
        }
        forms
    }

    fn answer(&mut self, decision: DecisionKind, cx: &mut Context<Self>) {
        let Some(req) = self.open_request(cx) else {
            return;
        };
        if !req.options.contains(&decision) {
            return;
        }
        // Questions and plans answer through their form (the answers, the
        // feedback typed).
        if let Some(form) = self.ask_forms.get(&req.id).cloned() {
            form.update(cx, |f, cx| f.decide(decision, cx));
            return;
        }
        self.store
            .update(cx, |s, cx| s.respond(req.thread_id, req.id, decision, cx));
    }

    fn interrupt(&mut self, cx: &mut Context<Self>) {
        let selected = self.store.read(cx).selected.clone();
        if let Some(id) = selected {
            self.store.update(cx, |s, cx| s.interrupt(id, cx));
        }
    }

    /// The left button is up again: the conversation's scrollbar may go.
    fn release_timeline(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.timeline_pressed, false) {
            cx.notify();
        }
    }

    /// What an empty `thread` says over its composer: which agent works in which
    /// folder. The folder is a link to choose another one when the program
    /// showing the chat keeps threads of other folders.
    fn render_working_folder(
        &self,
        thread: &loft_protocol::Thread,
        p: &Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let line = h_flex()
            .w_full()
            .max_w(px(520.))
            .flex_wrap()
            .justify_center()
            .gap_1()
            .text_xs()
            .text_color(p.faint_foreground)
            .child(format!("{} works in", harness_name(&thread.harness)));
        // A long folder ends in an ellipsis, on a line of its own.
        let folder = div().min_w_0().max_w_full().truncate().child(thread.cwd.clone());
        if self.store.read(cx).other_folders().is_none() {
            return line.child(folder).into_any_element();
        }
        let (id, cwd) = (thread.id.clone(), thread.cwd.clone());
        let folder = folder
            .id("working-folder")
            .text_color(p.info)
            .underline()
            .cursor_pointer()
            .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Choose the folder the agent works in").build(window, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.choose_working_folder(id.clone(), &cwd, window, cx);
            }));
        line.child(folder).into_any_element()
    }

    /// Ask for another folder for the empty thread `thread_id`, which works in
    /// `cwd`, and move it there once one is picked.
    fn choose_working_folder(&mut self, thread_id: ThreadId, cwd: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folders) = self.store.read(cx).other_folders() else {
            return;
        };
        let choosing = folders.choose(window, cx);
        let current = cwd.to_owned();
        cx.spawn(async move |this, cx| {
            let Some(dir) = choosing.await.filter(|dir| *dir != current) else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.store.update(cx, |store, cx| store.move_new_thread(thread_id, dir, cx));
            });
        })
        .detach();
    }

    fn render_thread(
        &mut self,
        thread: Entity<ThreadState>,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let composer = self.composer_for(&thread, window, cx);
        // The agent's commands and skills, asked up front so `/` lists them
        // before the thread's session has started.
        let ask = thread.read(cx).model.as_ref().and_then(|m| {
            (m.thread.harness.as_str() != loft_protocol::HarnessId::FAKE
                && m.thread.command_info.is_empty())
            .then(|| (m.thread.harness.as_str().to_owned(), m.thread.cwd.clone()))
        });
        if let Some((harness, cwd)) = ask {
            self.store
                .update(cx, |s, cx| s.ensure_commands(&harness, &cwd, cx));
        }
        // Put a saved draft back, once, when the thread first loads.
        let saved = thread.read(cx).model.as_ref().map(|m| {
            (
                m.thread.id.clone(),
                m.thread.draft_text().map(str::to_owned),
            )
        });
        if let Some((tid, draft)) = saved
            && self.drafts_restored.insert(tid)
            && let Some(draft) = draft
            && composer.read(cx).value().is_empty()
        {
            composer.update(cx, |c, cx| c.set_value(draft, window, cx));
        }
        let ask_forms = self.ask_forms_for(&thread, window, cx);
        let tl_size = self
            .timeline_sizes
            .entry(thread.read(cx).id.clone())
            .or_default()
            .clone();
        let turn_map = self.turn_map(&thread, p, cx);
        let find_bar = self.find_bar(&thread.read(cx).id.clone(), p, cx);
        let state = thread.read(cx);
        let Some(model) = state.model.as_ref() else {
            return v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .child(Spinner::new().color(p.muted_foreground))
                .into_any_element();
        };
        let thread_id = model.thread.id.clone();
        let running = model.running_turn().is_some();
        let stop_hint = crate::keymap::shown(crate::keymap::STOP, cx);
        // The empty composer shows the agent's suggested next message.
        let offers_suggestion =
            !running && suggestion(&model.thread).is_some() && composer.read(cx).value().is_empty();
        // Open approvals whose card isn't on screen (a background subagent's
        // step, or a step inside folded work) are pinned above the composer.
        let shown_items: std::collections::HashSet<usize> = state
            .rows
            .iter()
            .flat_map(|r| match r {
                crate::store::Row::Item(i) => vec![*i],
                crate::store::Row::ToolGroup { members } => members.clone(),
                crate::store::Row::WorkStep {
                    reasoning, tools, ..
                } => reasoning
                    .iter()
                    .copied()
                    .chain(tools.iter().copied())
                    .collect(),
                _ => vec![],
            })
            .collect();
        let pinned: Vec<AnyElement> = model
            .open_requests()
            .filter(|req| !crate::ask::is_form(req))
            .filter(|req| {
                let ix = req
                    .item_id
                    .as_ref()
                    .and_then(|id| model.items.iter().position(|i| &i.id == id));
                ix.is_none_or(|ix| !shown_items.contains(&ix))
            })
            .map(|req| {
                // Say whose request it is when a subagent asks.
                let from = req
                    .item_id
                    .as_ref()
                    .and_then(|id| model.items.iter().find(|i| &i.id == id))
                    .and_then(|i| i.parent_id.as_ref())
                    .and_then(|pid| model.items.iter().find(|i| &i.id == pid))
                    .and_then(|parent| match &parent.body {
                        loft_protocol::ItemBody::ToolCall { title, .. } => Some(title.clone()),
                        _ => None,
                    });
                v_flex()
                    .gap_1()
                    .children(from.map(|title| {
                        h_flex()
                            .gap_1p5()
                            .px_1()
                            .text_xs()
                            .text_color(p.muted_foreground)
                            .children(crate::brand::agent_logo(
                                model.thread.harness.as_str(),
                                px(12.),
                                p,
                            ))
                            .child(format!("Subagent “{title}” asks"))
                    }))
                    .child(crate::items::approval_card(
                        req,
                        &self.store,
                        p,
                        &model.thread.cwd,
                        &model.thread.harness,
                    ))
                    .into_any_element()
            })
            .collect();
        let pinned: Vec<AnyElement> = ask_forms
            .into_iter()
            .map(|f| f.into_any_element())
            .chain(pinned)
            .collect();
        let waiting = pinned.is_empty() && model.open_requests().next().is_some();
        // Nothing said yet, and nothing waiting to be.
        let empty = model.items.is_empty()
            && !state
                .rows
                .iter()
                .any(|r| matches!(r, crate::store::Row::Queued(_)));
        let known_models = self
            .store
            .read(cx)
            .models
            .get(&model.thread.harness)
            .cloned()
            .unwrap_or_default();
        // The model in use: the chosen one (by alias or resolved id), else
        // the agent's default.
        let model_name = match model.thread.model.clone() {
            Some(m) => known_models
                .iter()
                .find(|k| k.id == m || k.resolved_id.as_deref() == Some(m.as_str()))
                .map(|k| k.display_name.clone())
                .unwrap_or_else(|| pretty_model(&m)),
            None => known_models
                .iter()
                .find(|k| k.is_default)
                .map(|k| k.display_name.clone())
                .unwrap_or_else(|| harness_name(&model.thread.harness).into()),
        };
        let effort_name = model
            .thread
            .effort
            .as_deref()
            .map(|e| crate::model_picker::effort_label(e).to_owned());
        let (current_mode, permission_note) = crate::model_picker::composer_permissions(
            &model.thread.harness,
            model.thread.permission_mode,
            model.running_turn(),
        );
        let harness = model.thread.harness.clone();
        let scroller_state = state.scroller.clone();
        let following = scroller_state.read(cx).is_following_tail();
        let pending = self
            .attachments
            .get(&thread_id)
            .cloned()
            .unwrap_or_default();
        let strip = crate::attachments::strip(&pending, p, {
            let view = cx.entity().downgrade();
            let id = thread_id.clone();
            move |ix, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    if let Some(list) = this.attachments.get_mut(&id)
                        && ix < list.len()
                    {
                        list.remove(ix);
                    }
                    cx.notify();
                });
            }
        });

        let timeline = if empty {
            v_flex()
                .flex_1()
                // As wide as the column and no wider: what doesn't fit on
                // a line wraps onto the next.
                .w_full()
                .min_w_0()
                .px(p.gutter)
                .items_center()
                .justify_center()
                .gap_2()
                .text_color(p.muted_foreground)
                .child(
                    div()
                        .max_w_full()
                        .text_xl()
                        .text_center()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.foreground)
                        .child("What should we work on?"),
                )
                .when(!model.thread.is_started(), |column| {
                    column.children(self.project_picker.as_ref().map(|picker| picker(&thread_id, cx)))
                })
                .child(self.render_working_folder(&model.thread, p, cx))
                .into_any_element()
        } else {
            let thread = thread.clone();
            let store = self.store.clone();
            let palette = p.clone();
            v_flex()
                .flex_1()
                .min_h_0()
                .capture_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    if event.button == MouseButton::Left {
                        this.timeline_pressed = true;
                        cx.notify();
                    }
                }))
                .capture_any_mouse_up(cx.listener(|this, event: &MouseUpEvent, _, cx| {
                    if event.button == MouseButton::Left {
                        this.release_timeline(cx);
                    }
                }))
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.release_timeline(cx)),
                )
                .child(
                    MessageScroller::new("timeline", scroller_state, move |ix, window, cx| {
                        render_row(&thread, &store, &palette, ix, window, cx)
                    })
                    // It shows on every move, and following a working agent
                    // moves it all the time: only once you scroll away.
                    .scrollbar(!following || self.timeline_pressed)
                    .with_bottom_fade(p.background)
                    // Rows space themselves (`Palette::row_gap`); the
                    // scroller's own 32px gap under each row is too much.
                    .with_row_style(gpui_kit::StyleRefinement::default().pb(px(0.)))
                    .flex_1(),
                )
                .into_any_element()
        };

        let drop_accent = p.accent;
        self.draft_shown = self.has_draft(&thread_id, &composer, cx);
        // A phone has no key to queue a message (its Enter breaks the line):
        // while the agent works, stop turns into send once there is one.
        let stops = running && !(p.phone && self.draft_shown);
        let action = if stops {
            let id = thread_id.clone();
            round_button(
                "stop",
                p,
                IconName::Square,
                p.danger,
                gpui_kit::white(),
                cx.listener(move |this, _, _, cx| {
                    let id = id.clone();
                    this.store.update(cx, |s, cx| s.interrupt(id, cx));
                }),
            )
        } else {
            let id = thread_id.clone();
            let composer_h = composer.clone();
            round_button(
                "send",
                p,
                IconName::ArrowUp,
                if p.phone { gpui_kit::rgb(0x90caf9).into() } else { p.accent },
                p.accent_foreground,
                cx.listener(move |this, _, window, cx| {
                    this.submit(&id, &composer_h, window, cx, false);
                }),
            )
        };

        let page = v_flex()
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .relative()
                    .child(timeline)
                    .children(turn_map)
                    .children(find_bar)
                    .child({
                        let size = tl_size.clone();
                        let (drawn, visible) = {
                            let t = thread.read(cx);
                            (t.drawn_messages.clone(), t.visible_messages.clone())
                        };
                        gpui_kit::canvas(
                            move |bounds, window, _| {
                                if size.get() != bounds.size {
                                    size.set(bounds.size);
                                    window.refresh();
                                }
                                // Your messages drawn this frame that are in
                                // view (the list draws a little beyond it).
                                let mut now: Vec<usize> = drawn
                                    .borrow_mut()
                                    .drain()
                                    .filter(|(_, b)| {
                                        b.bottom() > bounds.top() && b.top() < bounds.bottom()
                                    })
                                    .map(|(row, _)| row)
                                    .collect();
                                now.sort_unstable();
                                if *visible.borrow() != now {
                                    *visible.borrow_mut() = now;
                                    window.refresh();
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full()
                    }),
            );
        if self.store.read(cx).is_closed(&thread_id) {
            return page.child(self.reopen_bar(p, cx)).into_any_element();
        }
        page
            .child(
                v_flex()
                    .child(
                        div().px(p.gutter).pt_1().flex().justify_center().child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .max_w(p.content_width)
                                .gap_1()
                                .when(!pinned.is_empty(), |d| {
                                    d.child(v_flex().gap_2().pb_2().children(pinned))
                                })
                                .when(waiting, |d| {
                                    d.child(
                                        h_flex()
                                            .gap_1p5()
                                            .px_2()
                                            .text_xs()
                                            .text_color(p.warning)
                                            .child(Icon::new(IconName::ShieldCheck).xsmall())
                                            .child(format!(
                                                "{} is waiting for your approval",
                                                harness_name(&model.thread.harness)
                                            )),
                                    )
                                })
                                .when_some(permission_note, |d, note| {
                                    d.child(div().px_2().pb_1().text_xs().text_color(p.warning).child(note))
                                })
                                .children(
                                    self.completion
                                        .as_ref()
                                        .filter(|c| c.thread_id == thread_id)
                                        .map(|c| {
                                            let view = cx.entity().downgrade();
                                            crate::completion::popover(c, p, move |ix, window, cx| {
                                                let _ = view.update(cx, |this, cx| {
                                                    this.accept_completion(Some(ix), window, cx)
                                                });
                                            })
                                        }),
                                ),
                        ),
                    )
                    .child(
                        v_flex()
                            .id("composer-card")
                            .test_support()
                            .items_center()
                            .when(!p.phone, |d| d.p_2().border_t_1().border_color(p.border))
                            .when(p.phone, |d| {
                                d.bg(p.background.blend(p.accent.opacity(0.08)))
                                    .mx(px(8.))
                                    .my(px(6.))
                                    .px(px(12.))
                                    .pt(px(6.))
                                    .pb(px(12.))
                                    .rounded(code_code_touch_kit::GROUP_RADIUS)
                                    .border_1()
                                    .border_color(p.foreground.opacity(0.12))
                            })
                            // While completions show, ↑/↓/⏎/⇥/esc drive them
                            // instead of the textarea.
                            // With nothing typed (or a recalled prompt
                            // as it came), they recall sent prompts.
                            .capture_action({
                                let id = thread_id.clone();
                                cx.listener(
                                    move |this,
                                          _: &gpui_kit::component::input::MoveUp,
                                          window,
                                          cx| {
                                        if let Some(c) = &mut this.completion {
                                            c.move_by(-1);
                                            cx.stop_propagation();
                                            cx.notify();
                                        } else if this.recall_step(&id, true, window, cx) {
                                            cx.stop_propagation();
                                        }
                                    },
                                )
                            })
                            .capture_action({
                                let id = thread_id.clone();
                                cx.listener(
                                    move |this,
                                          _: &gpui_kit::component::input::MoveDown,
                                          window,
                                          cx| {
                                        if let Some(c) = &mut this.completion {
                                            c.move_by(1);
                                            cx.stop_propagation();
                                            cx.notify();
                                        } else if this.recall_step(&id, false, window, cx) {
                                            cx.stop_propagation();
                                        }
                                    },
                                )
                            })
                            .capture_action(cx.listener(
                                |this, _: &gpui_kit::component::input::Enter, window, cx| {
                                    if this.completion.is_some() {
                                        cx.stop_propagation();
                                        this.accept_completion(None, window, cx);
                                    }
                                },
                            ))
                            .capture_action({
                                let id = thread_id.clone();
                                cx.listener(
                                    move |this,
                                          _: &gpui_kit::component::input::IndentInline,
                                          window,
                                          cx| {
                                        if this.completion.is_some() {
                                            cx.stop_propagation();
                                            this.accept_completion(None, window, cx);
                                        } else if this.take_suggestion(&id, window, cx) {
                                            cx.stop_propagation();
                                        }
                                    },
                                )
                            })
                            .capture_action(cx.listener(
                                |this, _: &gpui_kit::component::input::Escape, _, cx| {
                                    if this.completion.take().is_some() {
                                        cx.stop_propagation();
                                        cx.notify();
                                    }
                                },
                            ))
                            // ⌘V with an image on the clipboard attaches it;
                            // text pastes fall through to the textarea.
                            .capture_action({
                                let id = thread_id.clone();
                                cx.listener(
                                    move |this,
                                          _: &gpui_kit::component::input::Paste,
                                          window,
                                          cx| {
                                        this.paste_in_composer(&id, window, cx);
                                    },
                                )
                            })
                            .on_action({
                                let id = thread_id.clone();
                                cx.listener(move |this, paste: &PasteContent, _, cx| {
                                    this.take_paste(&id, &paste.0, cx);
                                })
                            })
                            .drag_over::<gpui_kit::ExternalPaths>(move |d, _, _, _| {
                                d.border_color(drop_accent)
                            })
                            .on_drop({
                                let id = thread_id.clone();
                                cx.listener(
                                    move |this, paths: &gpui_kit::ExternalPaths, _, cx| {
                                        this.attach_paths(
                                            id.clone(),
                                            paths.paths().to_vec(),
                                            cx,
                                        );
                                    },
                                )
                            })
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .max_w(p.content_width)
                                    .gap_2()
                                    .when(p.phone, |d| d.gap(px(6.)))
                                    .children(strip)
                                    .children(self.paste_chips(&thread_id, p, cx))
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("thread-composer-{thread_id}"))).test_support()
                                            .key_context("Composer")
                                            // ⌘↩ (Ctrl+Enter): into the running turn now.
                                            .on_action({
                                                let id = thread_id.clone();
                                                let composer = composer.clone();
                                                cx.listener(
                                                    move |this, _: &SteerMessage, window, cx| {
                                                        this.steer_or_approve(
                                                            &id, &composer, window, cx,
                                                        );
                                                    },
                                                )
                                            })
                                            .child(
                                                Textarea::new(&composer)
                                                    .appearance(false)
                                                    .when(!p.phone, |t| t.small())
                                                    .when(p.phone, |t| t.text_size(px(17.))),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .child(
                                                h_flex()
                                                    .gap_1()
                                                    .when(p.phone, |d| d.gap(px(8.)))
                                                    // In a narrow column the
                                                    // model's name gives way,
                                                    // never the send button.
                                                    .flex_1()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .child({
                                                        let id = thread_id.clone();
                                                        let attach = cx.listener(move |this, _, _, cx| {
                                                            this.pick_images(id.clone(), cx)
                                                        });
                                                        if p.phone {
                                                            round_button("attach", p, IconName::Plus, p.foreground.opacity(0.09), p.foreground, attach)
                                                        } else {
                                                            icon_button("attach", IconName::Paperclip, p, attach)
                                                        }
                                                    })
                                                    .child(self.model_picker_button(
                                                        &thread_id,
                                                        &harness,
                                                        model_name,
                                                        effort_name,
                                                        current_mode,
                                                        p,
                                                        window,
                                                        cx,
                                                    ))
                                                    .children(if p.phone {
                                                        None
                                                    } else {
                                                        self.context_button(&thread_id, &harness, p, cx)
                                                    }),
                                            )
                                            .child(
                                                h_flex()
                                                    .flex_none()
                                                    .gap_2()
                                                    .items_center()
                                                    .when(offers_suggestion && !p.phone, |d| {
                                                        d.child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(p.faint_foreground)
                                                                .child(format!(
                                                                    "{} to accept",
                                                                    crate::keymap::display("tab")
                                                                )),
                                                        )
                                                    })
                                                    .when(running && !stop_hint.is_empty(), |d| {
                                                        d.child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(p.faint_foreground)
                                                                .child(format!("{stop_hint} to stop")),
                                                        )
                                                    })
                                                    .child(action),
                                            ),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// What stands in place of the composer under a closed thread: the button that opens it
    /// again.
    fn reopen_bar(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let button = Button::new("reopen-thread")
            .label("Reopen")
            .primary()
            .cursor_pointer()
            .when(p.phone, |button| button.w_full().h(p.touch).rounded(code_code_touch_kit::GROUP_RADIUS))
            .on_click(cx.listener(|this, _, window, cx| {
                this.store.update(cx, |store, cx| store.reopen(cx));
                // On a phone the keyboard would cover the conversation being read.
                if !this.palette(cx).phone {
                    this.focus_composer(window, cx);
                }
            }));
        h_flex()
            .justify_center()
            .when(!p.phone, |bar| bar.p_2().border_t_1().border_color(p.border))
            .when(p.phone, |bar| bar.px(px(8.)).py(px(12.)))
            .child(button)
            .into_any_element()
    }

    /// The thread's title above the conversation, after the thread switch unless a
    /// program's title bar shows it, and at the other end where the thread works (on a
    /// phone both on a row of their own below, where the header's buttons leave them
    /// room, and the chat's title at the start with the thread switch at the other
    /// end), and the host being reached while it isn't.
    fn render_header(&mut self, title: String, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let work = self.render_work_menu(p, cx);
        let switch = (!self.switch_in_title_bar).then(|| self.render_thread_switch(p, cx));
        let destination = self.render_destination(p, cx);
        let title = div()
            .min_w_0()
            .truncate()
            .text_sm()
            .font_weight(FontWeight::MEDIUM)
            .when(self.switch_in_title_bar, |d| d.pl_2())
            .child(title);
        let (leading, trailing, below) = match crate::layout::Layout::of(cx).is_phone() {
            true => {
                let below = h_flex().gap_3().items_center().justify_between().child(title).children(destination);
                (self.title.clone().map(|title| title.render(p)), switch, Some(below))
            }
            false => (Some(h_flex().min_w_0().gap_3().items_center().children(switch).child(title)), destination, None),
        };
        let store = self.store.read(cx);
        let trouble = match (&store.conn, store.remote()) {
            (ConnState::Connected, _) => None,
            (ConnState::Connecting, None) => Some((p.warning, "Connecting…".to_owned())),
            (ConnState::Disconnected(_), None) => Some((p.danger, "Reconnecting…".to_owned())),
            (ConnState::Connecting, Some(host)) => {
                Some((p.warning, format!("Connecting to {host}…")))
            }
            (ConnState::Disconnected(_), Some(host)) => {
                Some((p.danger, format!("Reconnecting to {host}…")))
            }
        };
        // As tall as the host program's panel headers, its button as far from
        // the left edge as from the top and the bottom.
        let start = self.header_start(p, cx);
        let mut connection = trouble.map(|(dot, status)| {
            h_flex()
                .flex_none()
                .gap_1p5()
                .items_center()
                .text_xs()
                .text_color(p.muted_foreground)
                .child(div().size(px(7.)).rounded_full().bg(dot))
                .child(status)
        });
        let buttons = h_flex()
            .flex_none()
            .h(p.header_height - HEADER_LINE)
            .pl(px(5.))
            .pr_3()
            .gap_3()
            .items_center()
            .justify_between()
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_3()
                    .items_center()
                    .children(start)
                    .children(leading),
            )
            .child(
                h_flex()
                    .flex_none()
                    .gap_3()
                    .items_center()
                    .children(trailing)
                    // Only while the host isn't reached: connected goes without saying.
                    .when(!p.phone, |d| d.children(connection.take()))
                    .children(work),
            );
        v_flex()
            .flex_none()
            .bg(p.page)
            .when(!p.phone, |d| d.border_b_1().border_color(p.border))
            .child(buttons)
            .children(connection.map(|row| row.px_3().pb_1()))
            .children(below.map(|row| {
                // GPUI caps the radius at half the surface height. Clip the
                // taller background to the title row without moving the chat.
                let radius = code_code_touch_kit::SHEET_RADIUS;
                let surface = div()
                    .absolute()
                    .inset_0()
                    .min_h(radius * 2.)
                    .rounded_t(radius)
                    .bg(p.background.blend(p.page.opacity(0.15)));
                div().relative().overflow_hidden().child(surface).child(row.min_h(p.touch).px_3().py(px(8.)))
            }))
            .into_any_element()
    }

    /// The title of the thread the store selects; empty while it has none.
    fn selected_title(&self, cx: &gpui_kit::App) -> String {
        let store = self.store.read(cx);
        store
            .selected
            .as_ref()
            .and_then(|id| store.workspace.threads.iter().find(|t| &t.id == id))
            .map(|t| t.title.clone())
            .unwrap_or_default()
    }

    /// What a slow action is doing, while it does it.
    fn render_progress(&self, p: &Palette) -> Option<AnyElement> {
        let message = self.progress.clone()?;
        Some(
            h_flex()
                .flex_none()
                .px_4()
                .py_2()
                .text_sm()
                .bg(p.hover)
                .text_color(p.foreground)
                .child(message)
                .into_any_element(),
        )
    }

    /// What the store last said went wrong (or right), until dismissed.
    fn render_notice(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (message, error) = self.notice.clone()?;
        let message = match message.as_str() {
            text if error && disk_full(text) => {
                "The chat database or disk is full. Free up space on the agent’s machine. Some messages may be unsaved.".into()
            }
            "disconnected from agentloftd" | "not connected to agentloftd" => {
                if !matches!(self.store.read(cx).conn, ConnState::Connected) {
                    return None;
                }
                "Chat reconnected. Check whether the interrupted request completed before trying again.".into()
            }
            _ => message,
        };
        Some(
            h_flex()
                .id("notice")
                .test_support()
                .flex_none()
                .px_4()
                .py_2()
                .gap_2()
                .items_center()
                .text_sm()
                .bg(if error {
                    p.danger.opacity(0.12)
                } else {
                    p.hover
                })
                .text_color(if error { p.danger } else { p.foreground })
                .child(div().flex_1().min_w_0().child(message))
                .child(
                    div()
                        .id("notice-close")
                        .cursor_pointer()
                        .child(Icon::new(IconName::Close).small())
                        .claims_press()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.notice = None;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    /// No thread yet: connecting, or why the host can't be reached.
    fn render_waiting(&self, p: &Palette, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        // Only a visible desktop chat should create a thread. Recheck after
        // rendering in case another action selected or started one meanwhile.
        if !p.phone && self.store.read(cx).needs_thread() {
            cx.defer_in(window, |this, _, cx| {
                if this.store.read(cx).needs_thread() {
                    this.start_new(cx);
                }
            });
        }
        let why = match &self.store.read(cx).conn {
            ConnState::Disconnected(why) => Some(why.clone()),
            _ => None,
        };
        v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_3()
            .px_6()
            .text_color(p.muted_foreground)
            .child(Spinner::new().color(p.muted_foreground))
            .children(why.map(|why| div().max_w(px(560.)).text_sm().text_center().child(why)))
            .into_any_element()
    }
}

impl Render for ChatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let (header, body) = match self.screen.clone() {
            Screen::Threads => (None, self.render_threads(&p, window, cx)),
            Screen::Chat => {
                self.see_work_first_shown(cx);
                let header = self.render_header(self.selected_title(cx), &p, cx);
                let body = match self.store.read(cx).selected_thread() {
                    Some(thread) => self.render_thread(thread, &p, window, cx),
                    None => self.render_waiting(&p, window, cx),
                };
                (Some(header), body)
            }
        };
        v_flex()
            .key_context(CONTEXT)
            .size_full()
            .bg(p.background)
            .text_color(p.foreground)
            .on_action(cx.listener(|this, _: &Interrupt, _, cx| this.interrupt(cx)))
            .on_action(cx.listener(|this, _: &FindInThread, window, cx| this.open_find(window, cx)))
            .on_action(cx.listener(|this, _: &ApproveOnce, _, cx| {
                this.answer(DecisionKind::AllowOnce, cx);
            }))
            .on_action(cx.listener(|this, _: &ApproveSession, _, cx| {
                this.answer(DecisionKind::AllowSession, cx);
            }))
            .on_action(cx.listener(|this, _: &DenyRequest, _, cx| {
                this.answer(DecisionKind::Deny, cx);
            }))
            .children(header)
            .children(self.render_progress(&p))
            .children(self.render_notice(&p, cx))
            .child(body)
    }
}

fn round_button(
    id: &'static str,
    p: &Palette,
    icon: IconName,
    bg: gpui_kit::Hsla,
    fg: gpui_kit::Hsla,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    if p.phone {
        use gpui_kit_material::components::{ButtonSize, IconButton};
        use gpui_kit_material::icons::Icon as MaterialIcon;
        use gpui_kit_material::tokens::typography::BASE_PX;
        let button = IconButton::new(id, MaterialIcon::new(icon.path()).color(fg), id)
            .button_size(ButtonSize::ExtraSmall)
            .flex_none()
            .size(p.composer_button)
            .rounded_full()
            .bg(bg)
            .on_click(on_click);
        return code_code_touch_kit::with_rem_size(px(BASE_PX), button).into_any_element();
    }
    div()
        .id(id)
        .size(p.composer_button)
        .rounded_full()
        .bg(bg)
        .text_color(fg)
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|d| d.opacity(0.85))
        .child(Icon::new(icon).small())
        .claims_press()
        .on_click(on_click)
        .test_support()
        .into_any_element()
}

/// The catalog and the fallback formatter use different separators for Astra.
fn phone_model_name(name: &str) -> &str {
    match name.strip_prefix("GPT-").and_then(|rest| rest.split_once(['-', ' '])) {
        Some((_, "Astra")) => "Astra",
        _ => name,
    }
}

fn composer_placeholder(thread: &loft_protocol::Thread, phone: bool) -> String {
    match suggestion(thread) {
        Some(text) => text.to_owned(),
        None => placeholder_for(&thread.harness, phone),
    }
}

/// The suggested next message, while it can be taken (nothing running).
fn suggestion(thread: &loft_protocol::Thread) -> Option<&str> {
    thread
        .suggestion
        .as_deref()
        .filter(|_| thread.status == loft_protocol::ThreadStatus::Idle)
}

fn placeholder_for(h: &HarnessId, phone: bool) -> String {
    if phone {
        return "Scrie un mesaj…".into();
    }
    format!(
        "Ask {} to build, fix or explain something…",
        harness_name(h)
    )
}
/// A thread's numbers over all its turns: how full the context is now,
/// the tokens it has used, and what it has cost (when the agent says).
#[derive(Default)]
pub(crate) struct ThreadStats {
    pub(crate) context: Option<loft_protocol::ContextUse>,
    input: u64,
    cache_read: u64,
    cache_write: u64,
    output: u64,
    pub(crate) cost: Option<f64>,
    /// Some of the cost is an estimate at API prices.
    pub(crate) estimated: bool,
}

impl ThreadStats {
    fn total(&self) -> u64 {
        self.input + self.cache_read + self.cache_write + self.output
    }

    pub(crate) fn fraction(&self) -> Option<f32> {
        let c = self.context?;
        Some(c.tokens as f32 / c.window?.max(1) as f32)
    }
}

pub(crate) fn thread_stats(
    store: &Entity<AppStore>,
    id: &ThreadId,
    cx: &gpui_kit::App,
) -> Option<ThreadStats> {
    let prices = &store.read(cx).pricing;
    let catalog = store.read(cx).price_catalog.clone();
    let thread = store.read(cx).threads.get(id)?.read(cx);
    let model = thread.model.as_ref()?;
    let turns = &model.turns;
    let mut stats = ThreadStats {
        context: turns
            .iter()
            .rev()
            .filter(|t| {
                t.harness.as_ref().unwrap_or(&model.thread.harness) == &model.thread.harness
            })
            .find_map(|t| t.context),
        ..Default::default()
    };
    // A window said once (Claude says it at a turn's end) still holds.
    if let Some(c) = stats.context.as_mut()
        && c.window.is_none()
    {
        c.window = turns
            .iter()
            .rev()
            .filter(|t| {
                t.harness.as_ref().unwrap_or(&model.thread.harness) == &model.thread.harness
            })
            .find_map(|t| t.context?.window);
    }
    for turn in turns {
        let Some(u) = &turn.usage else { continue };
        stats.input += u.input_tokens;
        stats.cache_read += u.cache_read_tokens;
        stats.cache_write += u.cache_write_tokens;
        stats.output += u.output_tokens;
        // The agent's own figure, else the tokens at the model's API price.
        let estimate = || {
            let name = turn.model.as_deref().or(model.thread.model.as_deref())?;
            let context = turn.context.map(|c| c.tokens);
            let p = loft_config::pricing::price(name, context, prices, catalog.as_deref())?;
            stats.estimated = true;
            Some(
                (u.input_tokens as f64 * p.input
                    + u.cache_read_tokens as f64 * p.cache_read
                    + u.cache_write_tokens as f64 * p.cache_write
                    + u.output_tokens as f64 * p.output)
                    / 1e6,
            )
        };
        if let Some(c) = u.cost_usd.or_else(estimate) {
            *stats.cost.get_or_insert(0.) += c;
        }
    }
    (stats.context.is_some() || stats.total() > 0 || stats.cost.is_some()).then_some(stats)
}

/// "$0.42", "$12.30", "<$0.01".
pub(crate) fn format_cost(usd: f64) -> String {
    if usd > 0. && usd < 0.01 {
        "<$0.01".into()
    } else {
        format!("${usd:.2}")
    }
}

/// The accent, amber past 75%, red past 90% (as when the agent is about
/// to compact by itself).
fn context_color(fraction: Option<f32>, p: &Palette) -> gpui_kit::Hsla {
    match fraction {
        Some(f) if f >= 0.9 => p.danger,
        Some(f) if f >= 0.75 => p.warning,
        _ => p.accent,
    }
}

pub(crate) fn short_tokens(n: u64) -> String {
    match n {
        n if n >= 1_000_000 => format!("{:.1}M", n as f64 / 1e6),
        n if n >= 10_000 => format!("{}K", n / 1_000),
        n if n >= 1_000 => format!("{:.1}K", n as f64 / 1e3),
        n => n.to_string(),
    }
}

/// A 14 px ring: the track, and an arc clockwise from the top to `fraction`.
fn context_ring(fraction: f32, color: gpui_kit::Hsla, track: gpui_kit::Hsla) -> AnyElement {
    use gpui_kit::{PathBuilder, point};
    let fraction = fraction.clamp(0., 1.);
    gpui_kit::canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let center = bounds.center();
            let r = (bounds.size.width.min(bounds.size.height) / 2.) - px(1.5);
            let at = |turn: f32| {
                let a = turn * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                point(center.x + r * a.cos(), center.y + r * a.sin())
            };
            let arc = |from: f32, to: f32| {
                let steps = ((to - from) * 64.).ceil().max(1.) as usize;
                let mut b = PathBuilder::stroke(px(2.));
                b.move_to(at(from));
                for i in 1..=steps {
                    b.line_to(at(from + (to - from) * i as f32 / steps as f32));
                }
                b.build().ok()
            };
            if let Some(path) = arc(0., 1.) {
                window.paint_path(path, track);
            }
            if fraction > 0.
                && let Some(path) = arc(0., fraction.max(0.02))
            {
                window.paint_path(path, color);
            }
        },
    )
    .size(px(14.))
    .into_any_element()
}

/// Big enough to show as a chip rather than inline text.
fn is_large_paste(text: &str) -> bool {
    text.lines().count() > 20 || text.len() > 1500
}

fn human_bytes(n: usize) -> String {
    if n < 1024 {
        format!("{n} B")
    } else {
        format!("{:.1} KB", n as f64 / 1024.)
    }
}

/// The full pasted text, in a dialog.
fn show_pasted(text: String, window: &mut Window, cx: &mut gpui_kit::App) {
    use gpui_kit::component::WindowExt as _;
    use gpui_kit::component::button::{Button, ButtonVariants as _};
    use gpui_kit::component::dialog::{DialogClose, DialogFooter};
    use gpui_kit::component::text::TextView;
    let lines = text.lines().count();
    let size = human_bytes(text.len());
    let body = crate::items::plain_markdown(&text);
    window.open_dialog(cx, move |dialog, _, cx| {
        let dialog = crate::layout::Layout::of(cx).centered_dialog(dialog);
        let p = Palette::of(cx);
        let copy_text = text.clone();
        dialog
            .w(px(760.))
            .title(format!("Pasted text · {lines} lines · {size}"))
            .child(
                div()
                    .id("pasted-body")
                    .max_h(px(520.))
                    .overflow_y_scroll()
                    .p_3()
                    .rounded(px(10.))
                    .bg(p.muted)
                    .font_family(p.mono.clone())
                    .text_sm()
                    .child(TextView::markdown("pasted-text", body.clone()).selectable(true)),
            )
            .footer(
                DialogFooter::new().child(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("pasted-copy")
                                .cursor_pointer()
                                .label("Copy")
                                .icon(IconName::Copy)
                                .custom(p.ghost)
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                                        copy_text.clone(),
                                    ));
                                }),
                        )
                        .child(div().flex_1())
                        .child(
                            div().flex_none().child(
                                DialogClose::new().child(
                                    Button::new("pasted-close")
                                        .cursor_pointer()
                                        .label("Close")
                                        .outline(),
                                ),
                            ),
                        ),
                ),
            )
    });
}

fn icon_button(
    id: impl Into<SharedString>,
    icon: IconName,
    p: &Palette,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    let handler: ClickHandler = Box::new(on_click);
    div()
        .id(ElementId::Name(id.into()))
        .size(px(26.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.))
        .text_color(p.muted_foreground)
        .cursor_pointer()
        .hover(|d| d.bg(p.hover).text_color(p.foreground))
        .child(Icon::new(icon).small())
        .claims_press()
        .on_click(move |e, w, cx| handler(e, w, cx))
        .into_any_element()
}

/// A tick beside the timeline: a message you sent.
enum TurnMark {
    /// In a turn not loaded yet: its place in the thread's outline.
    Earlier {
        outline: usize,
        id: loft_protocol::ItemId,
    },
    /// Here: its row, and its item.
    Row { row: usize, item: usize },
}

fn turn_peek(items: &[loft_protocol::Item], message: usize) -> (String, String) {
    let item = &items[message];
    let reply = items
        .iter()
        .rev()
        .filter(|it| it.parent_id.is_none() && it.turn_id == item.turn_id)
        .find_map(|it| match &it.body {
            loft_protocol::ItemBody::AssistantMessage { text } => Some(text.as_str()),
            _ => None,
        });
    peek_text(item, reply)
}

/// A turn's card: `message` (the user's) and `reply`, the agent's last.
fn peek_text(item: &loft_protocol::Item, reply: Option<&str>) -> (String, String) {
    let loft_protocol::ItemBody::UserMessage { text, attachments } = &item.body else {
        return Default::default();
    };
    let title = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| l.chars().take(90).collect::<String>())
        .unwrap_or_else(|| match attachments.len() {
            0 => "Message".into(),
            1 => "Image".into(),
            n => format!("{n} images"),
        });
    let reply = reply
        .map(|t| {
            // Plain text: no Markdown emphasis, code ticks or headings.
            // Only as much of the reply as can fill the card is looked at.
            let mut flat = String::new();
            for word in t
                .split_whitespace()
                .map(|w| w.replace(['*', '`', '#'], ""))
                .filter(|w| !w.is_empty())
            {
                if !flat.is_empty() {
                    flat.push(' ');
                }
                flat.push_str(&word);
                if flat.chars().count() >= 220 {
                    break;
                }
            }
            flat.chars().take(220).collect::<String>()
        })
        .unwrap_or_default();
    (title, reply)
}

#[cfg(test)]
mod tests {
    use super::{Duration, SystemTime, phone_model_name, returned_to_window, tick_spacing};

    #[test]
    fn only_a_return_after_thirty_seconds_away_checks_the_chat() {
        let mut away = None;
        let start = SystemTime::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        assert!(!returned_to_window(&mut away, true, start));
        assert!(!returned_to_window(&mut away, false, start));
        assert!(!returned_to_window(&mut away, true, at(29)));
        assert!(!returned_to_window(&mut away, false, at(30)));
        assert!(!returned_to_window(&mut away, false, at(55)));
        assert!(returned_to_window(&mut away, true, at(60)));
        assert!(!returned_to_window(&mut away, true, at(120)));
    }

    #[test]
    fn phone_pill_shortens_astra_but_keeps_other_model_versions() {
        assert_eq!(phone_model_name("GPT-6.3-Astra"), "Astra");
        assert_eq!(phone_model_name("GPT-6.3 Astra"), "Astra");
        assert_eq!(phone_model_name("GPT-5.3 Codex"), "GPT-5.3 Codex");
        assert_eq!(phone_model_name("Sonnet 4.5"), "Sonnet 4.5");
    }

    #[test]
    fn the_turn_map_stays_within_the_conversation() {
        assert_eq!(tick_spacing(30, 1000.), 14.);
        assert_eq!(tick_spacing(100, 1000.), 5.);
        assert_eq!(tick_spacing(200, 400.), 2.);
    }
}
