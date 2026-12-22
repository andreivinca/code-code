//! The title bar uses the Projects watches even when the tree is hidden or filtered.
use std::collections::HashSet;

use agent_chat_ui::active::{ActiveThreads as _, ThreadSet};
use agent_chat_ui::chat::{SwitchRow, thread_buttons};
use agent_chat_ui::theme::Palette;
use code_code_core::kept_chats::ChatOwner;
use code_code_core::state::ChatProject;
use gpui_kit::*;
use loft_protocol::ThreadId;

use super::{ChatActiveThreads, ProjectsPanel};
use crate::theme;
use crate::workspace::NewChatThread;

impl ProjectsPanel {
    pub(crate) fn title_switch(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.shell.upgrade()?.read(cx).ide().read().active()?;
        let rows = self.switch_rows(ThreadSet::Active, cx);
        let dots: Vec<_> = rows.iter().map(|row| row.dot.state).collect();
        let switch = thread_buttons(&dots, false, &Palette::of(cx), |trigger, _| {
            trigger.tooltip("Switch threads (Ctrl+Tab)").on_click(|_, window, cx| {
                window.dispatch_action(Box::new(agent_chat_ui::workspace::ShowActiveThreads), cx);
            }).into_any_element()
        }, |button, cx| {
            button.tooltip_with_action("New thread", &NewChatThread, None)
                .on_click(cx.listener(|this, _, _, cx| this.create_thread(cx)))
        }, cx);
        Some(code_code_touch_kit::with_rem_size(theme::CHAT_REM_SIZE, switch).into_any_element())
    }

    pub(crate) fn switch_rows(&self, set: ThreadSet, cx: &App) -> Vec<SwitchRow<ChatProject>> {
        let Some(shell) = self.shell.upgrade() else {
            return Vec::new();
        };
        let shell = shell.read(cx);
        let engine = shell.ide();
        let ide = engine.read();
        let chats = &shell.chat.read(cx).chats;
        let mut rows = Vec::new();
        let mut seen = HashSet::new();
        for (ix, project) in ide.projects().iter().enumerate() {
            let owner = project.chat_project();
            let Some(store) = self.agents.store(&owner.machine) else {
                continue;
            };
            let dir = project.dir().to_string_lossy();
            let elsewhere = ide.chat_threads_elsewhere(owner.machine.as_deref(), &dir);
            let shown = chats.get(&owner).and_then(|chat| chat.shown_thread(cx));
            let active = match set {
                ThreadSet::Active => {
                    let kept = ChatActiveThreads::new(engine.clone(), owner.machine.clone(), dir.into_owned(), ChatOwner::Project(owner.path.clone()));
                    store.read(cx).live_active_threads(kept.list(), shown.as_ref())
                }
                ThreadSet::History => Vec::new(),
            };
            let name = match &owner.machine {
                Some(machine) => format!("{} · {machine}", project.name()),
                None => project.name().to_owned(),
            };
            for mut dot in self.agents.dots(project, set, &active, &elsewhere, cx) {
                // Older threads in a shared directory may belong to two projects.
                if !seen.insert((owner.machine.clone(), dot.id.clone())) {
                    continue;
                }
                if set == ThreadSet::Active && ide.active() == Some(ix) && shown.as_ref() == Some(&dot.id) {
                    dot.state.shown = true;
                }
                let key = match &owner.machine {
                    Some(machine) => format!("{machine}/{}", dot.id),
                    None => dot.id.0.clone(),
                };
                rows.push(SwitchRow { owner: owner.clone(), project: Some(name.clone()), key, dot });
            }
        }
        // Returning to a project can reuse its selection without updating its timestamp.
        if set == ThreadSet::Active {
            rows.sort_by_key(|row| (!row.dot.state.shown, std::cmp::Reverse(row.dot.touched_at_ms)));
        }
        rows
    }

    pub(crate) fn select(&mut self, owner: &ChatProject, id: ThreadId, cx: &mut Context<Self>) {
        let _ = self.shell.update(cx, |shell, cx| {
            let ix = shell.ide().read().owner_index(owner);
            let Ok(ix) = ix else {
                return;
            };
            if shell.ide().read().active() == Some(ix)
                && let Some(chat) = shell.chat.read(cx).chats.get(owner)
            {
                let view = chat.view.clone();
                view.update(cx, |view, cx| view.open_listed(id, cx));
            } else if let Err(error) = shell.ide().update(|ide| ide.switch_chat_thread(ix, id.0)) {
                shell.show_error("Could not show the thread", &format!("{error:#}"), cx);
            }
        });
    }

    pub(crate) fn close(&mut self, owner: &ChatProject, id: &ThreadId, cx: &mut Context<Self>) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let shell = shell.read(cx);
        if let Some(chat) = shell.chat.read(cx).chats.get(owner) {
            if shell.chat.read(cx).shows_thread(owner, id, cx) {
                let view = chat.view.clone();
                view.update(cx, |view, cx| view.close_active(id, cx));
            } else {
                // Closing in a background project must not open another thread there.
                let store = chat.store.clone();
                store.update(cx, |store, cx| store.close_active(id, cx));
            }
        } else if let Some(store) = self.agents.store(&owner.machine) {
            // A watched project need not have an open chat in this window.
            let engine = shell.ide().clone();
            let dir = {
                let ide = engine.read();
                let Ok(ix) = ide.owner_index(owner) else {
                    return;
                };
                ide.projects()[ix].dir().to_string_lossy().into_owned()
            };
            let kept = ChatActiveThreads::new(engine, owner.machine.clone(), dir, ChatOwner::Project(owner.path.clone()));
            kept.set(kept.list().into_iter().filter(|thread| &thread.id != id).collect());
            store.update(cx, |store, cx| store.close_active(id, cx));
        }
        cx.notify();
    }

    pub(crate) fn close_idle(&mut self, cx: &mut Context<Self>) {
        for row in self.switch_rows(ThreadSet::Active, cx) {
            if row.dot.state.can_close_as_idle() {
                self.close(&row.owner, &row.dot.id, cx);
            }
        }
    }

    pub(crate) fn create_thread(&mut self, cx: &mut Context<Self>) {
        let _ = self.shell.update(cx, |shell, cx| {
            let project = {
                let ide = shell.ide().read();
                let last = shell.chat.read(cx).last_project.as_ref().and_then(|owner| ide.owner_index(owner).ok());
                let Some(ix) = last.or_else(|| ide.active()) else {
                    return;
                };
                ide.projects()[ix].chat_project()
            };
            shell.new_chat_thread(&project, cx);
        });
    }
}
