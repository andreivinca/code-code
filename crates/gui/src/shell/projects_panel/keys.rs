//! Going through the Projects panel with the keyboard, from its search: Down and Up choose
//! a row, Enter shows it, and Left and Right on a machine or a project with threads fold
//! what is under it.

use agent_chat_ui::chat::in_family_order;
use gpui_kit::*;
use loft_protocol::ThreadId;

use super::ProjectsPanel;
use super::tree::Level;

/// A row of the panel that Enter does something with.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Choice {
    /// The project at this index of the engine's list.
    Project(usize),
    /// A thread of the project at the index.
    Thread(usize, ThreadId),
    /// The machine of this name.
    Machine(String),
}

impl Level<'_> {
    /// The rows the tree shows from this level down, in its order.
    fn choices(&self) -> Vec<Choice> {
        let mut choices = Vec::new();
        for row in &self.own {
            choices.push(Choice::Project(row.ix));
            if !row.collapsed {
                let threads = in_family_order(row.threads.iter().collect(), |thread| (&thread.id, thread.started_by.as_ref()));
                choices.extend(threads.into_iter().map(|thread| Choice::Thread(row.ix, thread.id.clone())));
            }
        }
        for (machine, level) in &self.added {
            choices.push(Choice::Machine(machine.name.clone()));
            choices.extend(level.iter().flat_map(Level::choices));
        }
        choices
    }
}

impl ProjectsPanel {
    /// Give the keyboard to the search, from which the arrows go through the list, starting
    /// at the project shown.
    pub fn focus_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chosen = self.ide.read().active().map(Choice::Project);
        self.search.update(cx, |search, cx| search.focus(window, cx));
        cx.notify();
    }

    /// The row the keyboard chose, while the keys go to the panel.
    pub(super) fn choice_shown(&self, window: &Window, cx: &App) -> Option<&Choice> {
        self.chosen.as_ref().filter(|_| self.search.focus_handle(cx).is_focused(window))
    }

    pub(super) fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() || !self.search.focus_handle(cx).is_focused(window) {
            return;
        }
        let taken = match event.keystroke.key.as_str() {
            "down" => self.step_choice(1, cx),
            "up" => self.step_choice(-1, cx),
            "enter" => self.show_choice(window, cx),
            "left" | "right" if self.search.read(cx).value().is_empty() => self.fold_choice(),
            _ => false,
        };
        if taken {
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// Choose the row `by` rows down (up when negative), staying in the list.
    fn step_choice(&mut self, by: isize, cx: &mut Context<Self>) -> bool {
        let choices = self.with_level(cx, |level| level.choices());
        let at = self.chosen.as_ref().and_then(|chosen| choices.iter().position(|choice| choice == chosen));
        let next = at.map_or(0, |at| at.saturating_add_signed(by).min(choices.len().saturating_sub(1)));
        self.chosen = choices.into_iter().nth(next);
        true
    }

    /// Do what a click on the row chosen does, once the panel's update is over: showing a
    /// project updates the panel.
    fn show_choice(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(chosen) = self.chosen.clone() else {
            return false;
        };
        let shell = self.shell.clone();
        match chosen {
            Choice::Machine(name) => self.toggle_machine(&name),
            Choice::Project(ix) => window.defer(cx, move |window, cx| {
                let _ = shell.update(cx, |shell, cx| shell.show_project_files(ix, window, cx));
            }),
            Choice::Thread(ix, thread) => {
                let Some(project) = self.ide.read().projects().get(ix).map(|project| project.reference()) else {
                    return false;
                };
                window.defer(cx, move |_, cx| {
                    let _ = shell.update(cx, |shell, cx| shell.show_chat_thread(&project, thread.0, cx));
                });
            }
        }
        true
    }

    /// Fold what is under the machine or project chosen, or unfold it.
    fn fold_choice(&self) -> bool {
        match &self.chosen {
            Some(Choice::Machine(name)) => self.toggle_machine(name),
            Some(Choice::Project(ix)) => self.ide.update(|ide| ide.toggle_thread_rows(*ix)),
            Some(Choice::Thread(..)) | None => return false,
        }
        true
    }
}
