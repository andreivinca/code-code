//! The thread's title and the thread switch as a desktop program shows them in its title
//! bar (code-code's) rather than in the chat's header, so that they name the thread whose
//! workspace the program shows below as well: the title, or while a thread made with its
//! project's commit pinned has no message yet, where it will work, a menu moving it
//! between the project's checkout and a worktree of its own; then a new thread, the
//! active threads' dots and the list of threads.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Sizable as _, h_flex};
use gpui_kit::{
    AnyElement, App, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div,
};
use loft_protocol::{CheckoutOrigin, Thread, ThreadWorkspace};

use super::ChatView;
use super::active::{Reveal, SwitchPlace};
use super::threads::row_title;
use crate::theme::Palette;

/// The thread's title and the thread switch of a chat, for a program's title bar.
pub struct TitleSwitch {
    chat: Entity<ChatView>,
    /// What the title says while the chat has no thread selected: the project's name.
    owner: SharedString,
    /// Shows the chat, before a new thread or the list shows in it.
    reveal: Reveal,
    _chat_changed: Subscription,
}

impl TitleSwitch {
    /// The title and switch of `chat`, which from now on shows neither in its header,
    /// saying `owner` while no thread is selected; `reveal` shows the chat.
    pub fn new(
        chat: Entity<ChatView>,
        owner: impl Into<SharedString>,
        reveal: Reveal,
        cx: &mut Context<Self>,
    ) -> Self {
        chat.update(cx, |chat, cx| chat.move_switch_to_title_bar(cx));
        let changed = cx.observe(&chat, |_, _, cx| cx.notify());
        Self {
            chat,
            owner: owner.into(),
            reveal,
            _chat_changed: changed,
        }
    }
}

impl Render for TitleSwitch {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (owner, reveal) = (self.owner.clone(), self.reveal.clone());
        self.chat
            .update(cx, |chat, cx| chat.render_title_switch(owner, reveal, cx))
    }
}

/// Where a thread works or will work, for people.
fn destination(thread: &Thread) -> String {
    let worktree = thread
        .checkout_origin
        .as_ref()
        .map_or("its own", |origin| origin.worktree_name.as_str());
    match &thread.workspace {
        ThreadWorkspace::Local => "Works in the project's files".to_owned(),
        ThreadWorkspace::NewWorktree { .. } => format!("Will work in worktree {worktree}"),
        ThreadWorkspace::Worktree { branch, .. } => {
            format!("Works in worktree {worktree}, on {branch}")
        }
        ThreadWorkspace::Released { branch, .. } => {
            format!("Worked in worktree {worktree}, on {branch}, since removed")
        }
    }
}

/// Whether `thread` may still move between its project's checkout and a worktree of its
/// own: it was made with its project's commit pinned and has sent nothing yet.
fn movable(thread: &Thread) -> bool {
    thread.checkout_origin.is_some()
        && !thread.is_started()
        && matches!(
            thread.workspace,
            ThreadWorkspace::Local | ThreadWorkspace::NewWorktree { .. }
        )
}

/// The first characters of commit `oid`, as Git shows it short.
fn short(oid: &str) -> &str {
    &oid[..oid.len().min(7)]
}

impl ChatView {
    /// Show the thread switch and the thread's title in a program's title bar from now
    /// on ([`TitleSwitch`]), not in the header.
    fn move_switch_to_title_bar(&mut self, cx: &mut Context<Self>) {
        self.switch_in_title_bar = true;
        cx.notify();
    }

    /// The thread's title, or where a movable one will work, then the switch.
    fn render_title_switch(
        &mut self,
        owner: SharedString,
        reveal: Reveal,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = Palette::of(cx);
        let title = self.render_title(owner, &p, cx);
        let switch = self.render_thread_switch(SwitchPlace::TitleBar(reveal), &p, cx);
        h_flex()
            .min_w_0()
            .gap_3()
            .items_center()
            .justify_end()
            .child(title)
            .child(switch)
            .into_any_element()
    }

    /// The selected thread's title, with where it works in its tooltip; `owner` while
    /// none is selected; the menu of where it works while it may still move.
    fn render_title(&self, owner: SharedString, p: &Palette, cx: &App) -> AnyElement {
        let store = self.store.read(cx);
        let thread = store
            .selected
            .as_ref()
            .and_then(|id| {
                store
                    .workspace
                    .threads
                    .iter()
                    .find(|thread| &thread.id == id)
            })
            .cloned();
        let branch = store.git().and_then(|git| git.branch.clone());
        let Some(thread) = thread else {
            return title_text(owner).into_any_element();
        };
        if let (true, Some(origin)) = (movable(&thread), thread.checkout_origin.as_ref()) {
            return self.render_destination_menu(&thread, origin, branch, p);
        }
        let (title, says) = (row_title(&thread), destination(&thread));
        let tooltip = format!("{title}\n{says}");
        title_text(title.into())
            .id("thread-title")
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .into_any_element()
    }

    /// The menu of where the movable `thread`, whose worktree starts at `origin`, works:
    /// its worktree or the project's checkout, on `branch` now (the one pinned when it is
    /// not known); choosing one moves it there.
    fn render_destination_menu(
        &self,
        thread: &Thread,
        origin: &CheckoutOrigin,
        branch: Option<String>,
        p: &Palette,
    ) -> AnyElement {
        let in_worktree = matches!(thread.workspace, ThreadWorkspace::NewWorktree { .. });
        let branch = branch.unwrap_or_else(|| origin.base_branch.clone());
        let label = match in_worktree {
            true => origin.worktree_name.clone(),
            false => format!("Local · {branch}"),
        };
        let worktree = format!(
            "Worktree {}, from {} at {}",
            origin.worktree_name,
            origin.base_branch,
            short(&origin.base_oid)
        );
        let local = format!("Local, on {branch}: the project's own files");
        let (store, id) = (self.store.clone(), thread.id.clone());
        Button::new("thread-destination")
            .custom(p.ghost)
            .small()
            .label(label)
            .dropdown_caret(true)
            .tooltip("Where the thread works; it can move until its first message")
            .dropdown_menu(move |menu, _, _| {
                let choose = |label: &str, checked: bool, to_worktree: bool| {
                    let (store, id) = (store.clone(), id.clone());
                    PopupMenuItem::new(label.to_owned())
                        .checked(checked)
                        .on_click(move |_, _, cx: &mut App| {
                            store.update(cx, |store, cx| {
                                store.set_thread_workspace(id.clone(), to_worktree, cx)
                            });
                        })
                };
                menu.item(choose(&worktree, in_worktree, true)).item(choose(
                    &local,
                    !in_worktree,
                    false,
                ))
            })
            .into_any_element()
    }
}

/// A title in the title bar, cut short when it does not fit.
fn title_text(text: SharedString) -> gpui_kit::Div {
    div()
        .min_w_0()
        .truncate()
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
        .child(text)
}
