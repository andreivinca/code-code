//! The title bar and Ctrl+Tab share a palette. Keep the cycling order stable
//! while agents work and commit only when Control is released.

use std::collections::HashMap;

use agent_chat_ui::active::ThreadSet;
use agent_chat_ui::chat::{ActiveList, SwitchRow, ThreadSwitch};
use agent_chat_ui::theme::Palette;
use gpui_kit::*;
use loft_protocol::ThreadId;

use super::WorkspaceView;
use crate::shell::{ProjectThreads, ThreadOwner};
use crate::ui::palette::{PaletteEvent, PaletteLayout};

struct ThreadPalette {
    threads: Entity<ProjectThreads>,
    list: ActiveList,
    order: Option<HashMap<String, usize>>,
    focus: FocusHandle,
    _activation: Subscription,
}

impl EventEmitter<PaletteEvent<()>> for ThreadPalette {}

impl WorkspaceView {
    // A key binding loses the distinction between a press and an OS repeat.
    // Repeats can still carry Ctrl after the user has released it.
    pub(super) fn on_thread_tab(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        if event.keystroke.key != "tab" || !modifiers.control || modifiers.alt || modifiers.platform {
            return;
        }
        cx.stop_propagation();
        window.prevent_default();
        let shift = if event.is_held {
            if !self.palette_view::<ThreadPalette>().is_some_and(|palette| palette.read(cx).order.is_some()) {
                return;
            }
            window.modifiers().shift
        } else {
            modifiers.shift
        };
        self.show_threads(Some(if shift {
            -1
        } else {
            1
        }), window, cx);
    }

    pub(super) fn show_threads(&mut self, step: Option<isize>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(palette) = self.palette_view::<ThreadPalette>() {
            if let Some(step) = step {
                palette.update(cx, |palette, cx| palette.cycle(step, window, cx));
            }
            return;
        }
        let threads = self.panels.threads.clone();
        let palette = cx.new(|cx| {
            let activation = cx.observe_window_activation(window, |_, window, cx| {
                if !window.is_window_active() {
                    cx.emit(PaletteEvent::Dismissed);
                }
            });
            ThreadPalette { threads, list: ActiveList::default(), order: None, focus: cx.focus_handle(), _activation: activation }
        });
        palette.update(cx, |palette, cx| match step {
            Some(step) => palette.cycle(step, window, cx),
            None => palette.open_list(true, window, cx),
        });
        self.show_palette_view(palette, |this, _, window, cx| this.focus_default(window, cx), window, cx);
    }
}

impl ThreadPalette {
    fn cycle(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.order.is_none() {
            let threads = self.threads.read(cx);
            let (rows, used) = (threads.rows(ThreadSet::Active, cx), threads.current(cx));
            let count = rows.len();
            let current = used.and_then(|(owner, thread)| rows.iter().position(|row| row.owner == owner && row.dot.id == thread));
            self.order = Some(rows.into_iter().enumerate().map(|(index, row)| (row.key, index)).collect());
            // Keep the keyboard gesture on the palette, outside the text input.
            self.open_list(false, window, cx);
            window.focus(&self.focus, cx);
            if count > 0 {
                let index = match current {
                    Some(at) => (at as isize + step).rem_euclid(count as isize) as usize,
                    None if step < 0 => count - 1,
                    None => 0,
                };
                self.highlight(index, cx);
            }
            return;
        }
        self.step(step, cx);
    }

    fn step(&mut self, step: isize, cx: &mut Context<Self>) {
        let (active, closed, _) = self.visible_rows(cx);
        let count = active.len() + closed.len();
        if count > 0 {
            let index = (self.cursor() as isize + step).rem_euclid(count as isize);
            self.highlight(index as usize, cx);
        }
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        let (active, closed, _) = self.visible_rows(cx);
        let count = active.len() + closed.len();
        let index = self.cursor().min(count.saturating_sub(1));
        match active.into_iter().chain(closed).nth(index) {
            Some(row) => self.select(&row.owner, row.dot.id, cx),
            None => cx.emit(PaletteEvent::Dismissed),
        }
    }
}

impl ThreadSwitch for ThreadPalette {
    type Owner = ThreadOwner;

    fn list(&self) -> &ActiveList {
        &self.list
    }

    fn list_mut(&mut self) -> &mut ActiveList {
        &mut self.list
    }

    fn rows(&self, set: ThreadSet, cx: &App) -> Vec<SwitchRow<ThreadOwner>> {
        let Some(order) = &self.order else {
            return self.threads.read(cx).rows(set, cx);
        };
        if set == ThreadSet::History {
            return Vec::new();
        }
        let mut rows = self.threads.read(cx).rows(set, cx);
        rows.retain(|row| order.contains_key(&row.key));
        rows.sort_by_key(|row| order[&row.key]);
        rows
    }

    /// Cycling goes by last use, to be back at the thread before with one Ctrl+Tab.
    fn is_tree(&self) -> bool {
        self.order.is_none()
    }

    fn select(&mut self, owner: &ThreadOwner, id: ThreadId, cx: &mut Context<Self>) {
        // Apply the gesture before another selection can arrive in the same frame.
        self.threads.update(cx, |threads, cx| threads.select(owner, id, cx));
        cx.emit(PaletteEvent::Chosen(()));
    }

    fn close(&mut self, owner: &ThreadOwner, id: &ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        self.threads.update(cx, |threads, cx| threads.close(owner, id, window, cx));
        cx.notify();
    }

    fn close_idle(&mut self, cx: &mut Context<Self>) {
        self.threads.update(cx, ProjectThreads::close_idle);
        cx.notify();
    }

    fn rename(&mut self, owner: &ThreadOwner, id: &ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        self.threads.update(cx, |threads, cx| threads.rename(owner, id, window, cx));
    }
}

impl Render for ThreadPalette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let layout = PaletteLayout::ACROSS_WINDOW;
        let height = (layout.max_height + px(44.)).min(window.viewport_size().height * 0.8);
        let list = self.render_active_list(relative(1.).into(), height, &Palette::of(cx), window, cx);
        layout.frame("thread-palette", cx).test_support()
            .track_focus(&self.focus)
            .on_modifiers_changed(cx.listener(|this, event: &ModifiersChangedEvent, _, cx| {
                if this.order.is_some() && !event.modifiers.control {
                    this.confirm(cx);
                }
            }))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => cx.emit(PaletteEvent::Dismissed),
                    "enter" => this.confirm(cx),
                    "down" => this.step(1, cx),
                    "up" => this.step(-1, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(list)
    }
}
