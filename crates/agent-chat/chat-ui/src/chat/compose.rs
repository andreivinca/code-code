// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf: crates/loft-ui/src/workspace/compose.rs, and changed: recall, the suggestion and threads as context only (no quoting, dragging or dev scripts).
//! What the composer takes in besides typing: a sent prompt recalled with
//! ↑ (`recall`) and another thread as context (`thread_ref`: picked after
//! `@`). The rules are in those modules; this is where they meet the
//! composer.

use super::ChatView;
use agent_chat_model::recall::{self, Recall, Step};
use crate::store::ThreadState;
use crate::theme::Palette;
use crate::thread_ref::{Found, Listed, MAX_THREADS, ThreadRef};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::TextareaState;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{
    AnyElement, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};
use loft_protocol::{ThreadId, ThreadStatus};
use std::collections::HashMap;

/// What the workspace keeps for all this.
#[derive(Default)]
pub(super) struct Composing {
    /// Where each thread's composer is in the prompts sent to it (↑/↓).
    recall: HashMap<ThreadId, Recall>,
    /// The thread chips a recalled prompt brought back with it (as their
    /// lines in `pasted`): they go again when recall moves on.
    recalled_threads: HashMap<ThreadId, Vec<String>>,
}

impl ChatView {
    // -- a sent prompt, recalled ---------------------------------------------

    /// ↑ (`back`) or ↓ in `thread_id`'s composer. `true`: it recalled a
    /// prompt and the key is spent; `false`: the composer keeps the key
    /// (something is being written in it).
    pub(super) fn recall_step(
        &mut self,
        thread_id: &ThreadId,
        back: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(composer) = self.composers.get(thread_id).cloned() else {
            return false;
        };
        // The keys of the composer itself, not of a field in a popover of
        // its card (the model picker's search).
        if !composer.read(cx).focus_handle(cx).is_focused(window) {
            return false;
        }
        let current = composer.read(cx).value().to_string();
        let recall = self.composing.recall.entry(thread_id.clone()).or_default();
        if !recall.shows(&current) {
            // Not, or no longer, a recalled prompt as it came: the chips
            // one brought stay, as the user's own.
            self.composing.recalled_threads.remove(thread_id);
            if !current.is_empty() {
                recall.reset();
                return false;
            }
        }
        let history = match self.store.read(cx).threads.get(thread_id) {
            Some(thread) => prompts(thread.read(cx)),
            None => Vec::new(),
        };
        let step = if back {
            recall.back(&current, &history)
        } else {
            recall.forward(&current, &history)
        };
        match step {
            Step::Pass => false,
            Step::Stay => true,
            Step::Show(text) => {
                self.recall_threads(thread_id, &text, cx);
                // An edit like any other: it can be undone, and the draft
                // follows it.
                composer.update(cx, |c, cx| {
                    c.set_selected_range(0..current.len(), cx);
                    c.replace(text, window, cx);
                });
                true
            }
        }
    }

    // -- the agent's suggested next message ---------------------------------

    /// ⇥ in an empty composer: the agent's suggested next message goes in,
    /// to send as it is or edit. `false`: there is none to take, and the
    /// key is the composer's.
    pub(super) fn take_suggestion(
        &mut self,
        thread_id: &ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(composer) = self.composers.get(thread_id).cloned() else {
            return false;
        };
        if !composer.read(cx).focus_handle(cx).is_focused(window)
            || !composer.read(cx).value().is_empty()
        {
            return false;
        }
        let text = self
            .store
            .read(cx)
            .threads
            .get(thread_id)
            .and_then(|t| t.read(cx).model.as_ref())
            .and_then(|m| super::suggestion(&m.thread))
            .map(str::to_owned);
        let Some(text) = text else {
            return false;
        };
        // An edit like any other: it can be undone, and the draft follows.
        composer.update(cx, |c, cx| c.replace(text, window, cx));
        true
    }

    /// The threads sent along with the prompt now recalled (`text`) wait
    /// as chips again, in place of those the prompt recalled before
    /// brought. Chips the user added, or kept by editing, are theirs.
    fn recall_threads(&mut self, thread_id: &ThreadId, text: &str, cx: &mut Context<Self>) {
        let before = self
            .composing
            .recalled_threads
            .remove(thread_id)
            .unwrap_or_default();
        if let Some(waiting) = self.pasted.get_mut(thread_id) {
            waiting.retain(|line| !before.contains(line));
        }
        let sent_with: Vec<ThreadRef> = match self.store.read(cx).threads.get(thread_id) {
            Some(thread) if !text.is_empty() => said(thread.read(cx))
                .rev()
                .map(crate::thread_ref::split)
                .find(|(typed, _)| typed.trim() == text)
                .map(|(_, threads)| threads)
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let mut brought = Vec::new();
        for thread in sent_with {
            let line = thread.to_text();
            let waiting = self.pasted.entry(thread_id.clone()).or_default();
            if !waiting.contains(&line) {
                waiting.push(line.clone());
                brought.push(line);
            }
        }
        if !brought.is_empty() {
            self.composing
                .recalled_threads
                .insert(thread_id.clone(), brought);
        }
        cx.notify();
    }

    /// Whether `composer` holds a recalled prompt as it was put there (no
    /// completions are offered for it: ↑ and ↓ are recall's).
    pub(super) fn shows_recalled(
        &self,
        thread_id: &ThreadId,
        composer: &Entity<TextareaState>,
        cx: &gpui_kit::App,
    ) -> bool {
        self.composing
            .recall
            .get(thread_id)
            .is_some_and(|recall| recall.shows(composer.read(cx).value().as_ref()))
    }

    // -- another thread as context -------------------------------------------

    /// The threads `@query` offers in `thread_id`'s composer.
    pub(super) fn matching_threads(
        &self,
        thread_id: &ThreadId,
        query: &str,
        cx: &gpui_kit::App,
    ) -> Vec<Found> {
        let workspace = &self.store.read(cx).workspace;
        let listed: Vec<Listed<'_>> = workspace
            .threads
            .iter()
            .map(|t| Listed {
                id: &t.id,
                title: &t.title,
                project: &t.project_id,
                project_name: workspace
                    .projects
                    .iter()
                    .find(|p| p.id == t.project_id)
                    .map_or("", |p| p.name.as_str()),
                active_ms: t.updated_at_ms,
                hidden: t.status == ThreadStatus::Archived || !t.is_started(),
            })
            .collect();
        crate::thread_ref::match_threads(&listed, thread_id, query, MAX_THREADS)
    }

    /// Add `thread` to the message being written in `to`'s composer. It
    /// waits with the large pastes (`pasted`), as the line that will be
    /// sent, and is drawn as a chip (`thread_chip`): sending needs to know
    /// nothing about it.
    pub(super) fn add_thread_ref(
        &mut self,
        to: &ThreadId,
        thread: ThreadRef,
        cx: &mut Context<Self>,
    ) {
        if &thread.id == to {
            return;
        }
        let line = thread.to_text();
        let waiting = self.pasted.entry(to.clone()).or_default();
        if !waiting.contains(&line) {
            waiting.push(line);
        }
        cx.notify();
    }

    /// A thread waiting in the composer (entry `ix` of `pasted`): its
    /// chip, with a ✕ to take it out again.
    pub(super) fn thread_chip(
        &self,
        thread_id: &ThreadId,
        ix: usize,
        thread: &ThreadRef,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tid = thread_id.clone();
        crate::thread_ref::chip(thread, p)
            .pr_1()
            .child(
                div()
                    .id(SharedString::from(format!("thread-ref-remove-{ix}")))
                    .cursor_pointer()
                    .p(px(3.))
                    .rounded(px(5.))
                    .text_color(p.muted_foreground)
                    .hover(|d| d.bg(p.selected).text_color(p.foreground))
                    .child(Icon::new(IconName::X).xsmall())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(list) = this.pasted.get_mut(&tid)
                            && ix < list.len()
                        {
                            list.remove(ix);
                        }
                        cx.notify();
                    })),
            )
            .into_any_element()
    }
}

/// The prompts sent in a thread, oldest first, for ↑ to step through: as
/// typed, without the lines that stand for thread chips (`recall_threads`
/// brings those back as chips).
fn prompts(thread: &ThreadState) -> Vec<String> {
    recall::history(said(thread).map(|text| crate::thread_ref::split(text).0))
}

/// What the user said to this thread's agent (not what an agent said to
/// one of its own), oldest first.
fn said(thread: &ThreadState) -> impl DoubleEndedIterator<Item = &str> {
    let items = thread.model.as_ref().map_or(&[][..], |m| &m.items[..]);
    // A long thread's earlier turns aren't here: their outline has what
    // was said in them.
    let earlier = thread
        .model
        .as_ref()
        .into_iter()
        .flat_map(|m| m.not_loaded())
        .map(|o| &o.message);
    earlier.chain(items).filter_map(|item| match &item.body {
        loft_protocol::ItemBody::UserMessage { text, .. } if item.parent_id.is_none() => {
            Some(text.as_str())
        }
        _ => None,
    })
}
