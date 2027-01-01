//! The messages the user wrote that the host has not confirmed yet: every chat of the program
//! shares them ([`agent_chat_model::outbox`]), shows those of its threads after the queue, and
//! sends them to the host it is connected to; and the checks beside the user's messages.

use std::path::Path;
use std::rc::Rc;

pub use agent_chat_model::outbox::{Checks, LOOK_EVERY};
use agent_chat_model::outbox::{Courier, Outbox, Standing, Unsent};
use gpui_kit::assets::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{AnyElement, App, AppContext as _, ClickEvent, Context, Entity, Global, InteractiveElement as _, IntoElement as _, ObjectFit, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _, StyledImage as _, Task, TestSupportExt as _, Window, div, px, relative};
use loft_protocol::{Delivery, MessageId, Request, ThreadId};

use crate::attachments::{PendingImage, file_tile};
use crate::store::{AppStore, Outgoing, StoreEvent};
use crate::theme::Palette;

/// How much of a message shows while it is not confirmed, in lines.
const SHOWN_LINES: usize = 12;

/// The outbox of all the chats of the program.
struct OutboxHere {
    outbox: Outbox,
    /// Notifies when what it holds changes.
    changed: Entity<()>,
    /// Looks for what other programs left unsent.
    _looks: Task<()>,
}

impl Global for OutboxHere {}

/// Keep what the program's chats have unsent in the folder `dir`, where it is found again
/// after a restart. To be called before the first chat opens; without it, what is unsent is
/// kept as long as the program runs.
pub fn keep_unsent_in(dir: &Path, cx: &mut App) {
    let changed = cx.new(|_| ());
    let outbox = Outbox::open(dir);
    let looks = cx.spawn({
        let outbox = outbox.clone();
        async move |cx| {
            loop {
                cx.background_executor().timer(LOOK_EVERY).await;
                if outbox.take_left() {
                    cx.update(outbox_changed);
                }
            }
        }
    });
    cx.set_global(OutboxHere { outbox, changed, _looks: looks });
}

/// What sends the messages of the program's outbox for one more chat, or client watching a
/// host, which `cx` is of: it follows the outbox from now on.
pub(crate) fn courier_of_program(cx: &mut Context<AppStore>) -> Courier {
    if !cx.has_global::<OutboxHere>() {
        let changed = cx.new(|_| ());
        cx.set_global(OutboxHere { outbox: Outbox::default(), changed, _looks: Task::ready(()) });
    }
    let here = cx.global::<OutboxHere>();
    let (outbox, changed) = (here.outbox.clone(), here.changed.clone());
    cx.observe(&changed, |store, _, cx| store.follow_outbox(cx)).detach();
    cx.on_release(|store, cx| {
        if store.courier.leave() {
            outbox_changed(cx);
        }
    })
    .detach();
    Courier::sharing(outbox)
}

/// What the program's outbox holds changed.
pub(crate) fn outbox_changed(cx: &mut App) {
    let changed = cx.global::<OutboxHere>().changed.clone();
    changed.update(cx, |_, cx| cx.notify());
}

impl AppStore {
    /// The messages the program's chats have unsent.
    pub(crate) fn outbox(&self) -> &Outbox {
        self.courier.outbox()
    }

    /// The user wrote `message` in the thread `id`: it shows there at once, and goes as
    /// `delivery` says as soon as the host can be reached.
    pub(crate) fn write(&mut self, id: ThreadId, message: Outgoing, delivery: Delivery, cx: &mut Context<Self>) {
        if !self.can_send(&id, cx) {
            self.give_back(id, message, cx);
            return;
        }
        self.write_anyway(id, message, delivery, cx);
    }

    /// As [`Self::write`], in a thread that need not be the one selected, nor its workspace
    /// open yet.
    pub(crate) fn write_anyway(&mut self, id: ThreadId, message: Outgoing, delivery: Delivery, cx: &mut Context<Self>) {
        let files = message.attachments();
        self.outbox().write(&id, self.workspace.thread(&id), self.workspace_moving(&id), message.text, files, delivery);
        self.send_waiting(cx);
        outbox_changed(cx);
    }

    /// Send the messages that wait for this host, the first of each thread.
    pub(crate) fn send_waiting(&mut self, cx: &mut Context<Self>) {
        while self.client.is_some()
            && self.ws_ready
            && let Some((id, request)) = self.courier.next(&self.workspace.threads)
        {
            self.send_unsent(id, request, cx);
            outbox_changed(cx);
        }
    }

    /// Ask `request` of the host for the message `id`, and what it takes after that.
    fn send_unsent(&mut self, id: MessageId, request: Request, cx: &mut Context<Self>) {
        self.request_result(request, cx, move |store, answer, cx| {
            match store.courier.answered(&id, answer) {
                Some(next) => store.send_unsent(id, next, cx),
                None => {
                    if let Some(Standing::Refused(reason)) = store.outbox().get(&id).map(|message| message.standing()) {
                        store.fail(format!("Your message was not sent: {reason}"), cx);
                    }
                    store.send_waiting(cx);
                }
            }
            outbox_changed(cx);
        });
    }

    /// The outbox changed: show it in the threads open here, and send what waits for this host.
    pub(crate) fn follow_outbox(&mut self, cx: &mut Context<Self>) {
        if self.selected.is_some()
            && let Some(trouble) = self.outbox().take_trouble()
        {
            self.fail(trouble, cx);
        }
        for thread in self.threads.values() {
            thread.update(cx, |thread, cx| thread.follow_outbox(cx));
        }
        self.send_waiting(cx);
        cx.notify();
    }

    /// The user has the message `id`, not sent or of unknown fate, sent again.
    fn send_again(&mut self, id: &MessageId, cx: &mut Context<Self>) {
        let Some(message) = self.outbox().get(id) else {
            return;
        };
        if self.can_send(&message.thread, cx) {
            self.outbox().send_again(id, self.workspace.thread(&message.thread));
            outbox_changed(cx);
        }
    }

    fn drop_unsent(&mut self, id: &MessageId, cx: &mut Context<Self>) {
        self.outbox().drop_message(id);
        outbox_changed(cx);
    }

    /// Take the message `id` out to change it: its text, and what was attached.
    pub(crate) fn take_unsent_to_edit(&mut self, id: &MessageId, cx: &mut Context<Self>) -> Option<Outgoing> {
        let message = self.outbox().take_to_edit(id)?;
        outbox_changed(cx);
        Some(Outgoing::new(message.text, message.files.iter().filter_map(PendingImage::from_attachment).collect()))
    }
}

/// The checks of the message `key`, which say `meaning` in words; none while it was not sent.
pub(crate) fn render_checks(checks: Checks, meaning: &'static str, key: &str, p: &Palette) -> Option<AnyElement> {
    let (icon, color) = match checks {
        Checks::None => return None,
        Checks::One => (IconName::Check, p.faint_foreground),
        Checks::Two => (IconName::CheckCheck, p.faint_foreground),
        Checks::Blue => (IconName::CheckCheck, p.taken),
    };
    let check = div()
        .id(SharedString::from(format!("checks-{key}")))
        .test_support()
        .flex()
        .items_center()
        .role(Role::Image)
        .aria_label(meaning)
        .tooltip(move |window, cx| Tooltip::new(meaning).build(window, cx))
        .child(Icon::new(icon).with_size(px(14.)).text_color(color));
    Some(check.into_any_element())
}

/// The message `message`, which the host has not confirmed yet, with `files` attached: the
/// user's bubble as the conversation will have it, and what they may do with it meanwhile.
pub(crate) fn render_unsent(store: &Entity<AppStore>, message: &Unsent, files: &[PendingImage], p: &Palette) -> AnyElement {
    let standing = message.standing();
    let (text, threads) = crate::thread_ref::split(&message.text);
    let mut tiles = h_flex().gap_2().justify_end().flex_wrap();
    for (ix, file) in files.iter().enumerate() {
        let tile = div().id(SharedString::from(format!("unsent-{}-file-{ix}", message.id))).h(px(44.)).rounded(px(12.)).overflow_hidden().border_1().border_color(p.border);
        tiles = tiles.child(match &file.preview {
            Some(preview) => tile.w(px(44.)).child(gpui_kit::img(preview.clone()).size_full().object_fit(ObjectFit::Cover)),
            None => file_tile(tile, &file.name, p).pr_3(),
        });
    }
    let waits = matches!(standing, Standing::Waiting | Standing::Held);
    let label = SharedString::from(standing.label());
    let state = match &standing {
        Standing::Waiting | Standing::Held => Some(("Not sent yet".into(), p.faint_foreground)),
        Standing::Unsure | Standing::Refused(_) => Some((label.clone(), p.danger)),
        Standing::Sent | Standing::Arrived => None,
    };
    let written = agent_chat_model::reports::local_time_ms(message.written_at_ms);
    v_flex()
        .id(SharedString::from(format!("unsent-{}", message.id)))
        .test_support()
        .items_end()
        .gap_1p5()
        .pt_5()
        .when(!files.is_empty(), |d| d.child(tiles))
        .when(!threads.is_empty(), |d| d.child(h_flex().max_w(relative(0.82)).gap_2().justify_end().flex_wrap().children(threads.iter().map(|thread| crate::thread_ref::chip(thread, p)))))
        .when(!text.is_empty(), |d| {
            let bubble = div().max_w(relative(0.82)).px_4().py(px(9.)).rounded(px(18.)).bg(p.bubble).text_color(p.foreground);
            d.child(bubble.child(div().line_clamp(SHOWN_LINES).child(text.to_string())))
        })
        .child(
            h_flex()
                .max_w(relative(0.82))
                .min_h(px(22.))
                .gap_1()
                .flex_wrap()
                .justify_end()
                .items_center()
                .text_xs()
                .children(state.map(|(words, color): (SharedString, _)| {
                    div()
                        .id(SharedString::from(format!("unsent-state-{}", message.id)))
                        .test_support()
                        .role(Role::Status)
                        .aria_label(label.clone())
                        .text_color(color)
                        .child(words)
                        .when(waits, |d| d.tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx)))
                }))
                .when(standing.needs_user(), |d| {
                    d.child(action("unsent-again", IconName::RotateCcw, "Send again", store, message, p, |store, _, id, cx| store.send_again(id, cx)))
                })
                .when(message.is_editable(), |d| {
                    d.child(action("unsent-edit", IconName::SquarePen, "Edit", store, message, p, |_, thread_id, id, cx| {
                        cx.emit(StoreEvent::EditUnsent { thread_id: thread_id.clone(), id: id.clone() })
                    }))
                })
                .when(message.is_droppable(), |d| {
                    d.child(action("unsent-drop", IconName::X, "Remove", store, message, p, |store, _, id, cx| store.drop_unsent(id, cx)))
                })
                .children(written.map(|time| div().text_color(p.faint_foreground).child(time)))
                .children(render_checks(standing.checks(), standing.checks().label(), message.id.as_str(), p)),
        )
        .into_any_element()
}

/// The button `name` under `message`, which does `act` to it.
fn action(name: &str, icon: IconName, label: &'static str, store: &Entity<AppStore>, message: &Unsent, p: &Palette, act: fn(&mut AppStore, &ThreadId, &MessageId, &mut Context<AppStore>)) -> AnyElement {
    let (store, thread, id) = (store.clone(), message.thread.clone(), message.id.clone());
    div()
        .id(SharedString::from(format!("{name}-{}", message.id)))
        .test_support()
        .role(Role::Button)
        .aria_label(label)
        .px_1p5()
        .py(px(3.))
        .rounded(px(6.))
        .cursor_pointer()
        .text_color(p.muted_foreground)
        .hover(|d| d.bg(p.hover).text_color(p.foreground))
        .child(Icon::new(icon).xsmall())
        .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
        .on_click(move |_: &ClickEvent, _: &mut Window, cx| store.update(cx, |store, cx| act(store, &thread, &id, cx)))
        .into_any_element()
}

/// What is attached to `message`, to be drawn.
pub(crate) fn files_of(message: &Unsent) -> Rc<[PendingImage]> {
    message.files.iter().filter_map(PendingImage::from_attachment).collect()
}
