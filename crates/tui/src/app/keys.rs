//! What the keys do: first in what is open over the panels, then those that work
//! everywhere, then in the panel that has the keyboard.

use code_code_core::state::{RightPanelTab, Side};
use code_code_core::workspace::{Command, Step};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{Action, App};
use crate::app::actions::Places;
use crate::layout::Panel;
use crate::overlays::{Overlay, Wanted};
use crate::workspace::WorkspaceView;

impl App {
    pub(super) fn on_key(&mut self, key: KeyEvent) {
        let key = plain(key);
        if let Some(prompt) = self.prompts.front_mut() {
            if let Some(button) = prompt.key(key) {
                self.answer(button);
            }
            return;
        }
        if let Some(overlay) = &mut self.overlay {
            let action = match overlay {
                Overlay::Menu(menu) => menu.key(key),
                Overlay::Palette(palette) => palette.key(key),
                Overlay::Threads(threads) => threads.key(key, &self.chats),
                Overlay::Form(form) => form.key(key),
                Overlay::Labels(labels) => labels.key(key),
            };
            if let Some(action) = action {
                self.perform(action);
            }
            return;
        }
        if let Some(action) = everywhere(key) {
            return self.perform(action);
        }
        // A chat has its own use of some of the keys below.
        if self.chats.chat_in(self.focus).is_some_and(|chat| chat.key(key)) {
            return;
        }
        if self.focus == Panel::Editor
            && self.notice().is_none()
            && let Some(action) = self.view().and_then(|view| view.query_key(key))
        {
            return self.perform(action);
        }
        if self.focus != Panel::Bottom
            && let Some(action) = outside_terminals(key)
        {
            return self.perform(action);
        }
        self.panel_key(key);
    }

    /// Pass `key` to the panel that has the keyboard.
    fn panel_key(&mut self, key: KeyEvent) {
        let action = match self.focus {
            Panel::Projects => {
                let searched = self.projects.search.text().to_string();
                let action = self.projects.key(key);
                if self.projects.search.text() != searched {
                    self.search_projects(self.projects.search.text().to_string());
                }
                action
            }
            Panel::Right => {
                let tab = self.ide.read().window().right_panel_tab();
                let query = self.view().map(|view| view.search.query().to_string());
                let action = self.view().and_then(|view| view.right_key(tab, key));
                if self.view().map(|view| view.search.query().to_string()) != query {
                    self.search();
                }
                action
            }
            Panel::Editor if self.notice().is_some() => match key.code {
                KeyCode::Enter => self.notice().and_then(|notice| notice.first_action()),
                _ => None,
            },
            Panel::Editor => {
                let action = self.view().and_then(|view| view.editor_key(key));
                self.report_caret();
                action
            }
            Panel::Bottom => self.view().and_then(|view| view.bottom_key(key)),
            Panel::Lead | Panel::Chat => None,
        };
        if let Some(action) = action {
            self.perform(action);
        }
    }

    /// What was pasted into the terminal code-code runs in.
    pub(super) fn on_paste(&mut self, text: &str) {
        if let Some(prompt) = self.prompts.front_mut() {
            return prompt.paste(text);
        }
        if let Some(overlay) = &mut self.overlay {
            match overlay {
                Overlay::Palette(palette) => palette.paste(text),
                Overlay::Threads(threads) => threads.paste(text),
                Overlay::Form(form) => form.paste(text),
                Overlay::Menu(_) | Overlay::Labels(_) => {}
            }
            return;
        }
        match self.focus {
            Panel::Projects if self.projects.is_searching => {
                self.projects.search.insert(text);
                self.search_projects(self.projects.search.text().to_string());
            }
            Panel::Right => {
                let tab = self.ide.read().window().right_panel_tab();
                if self.view().is_some_and(|view| view.paste_right(tab, text)) {
                    self.search();
                }
            }
            Panel::Editor if self.notice().is_some() => {}
            Panel::Editor => {
                if let Some(view) = self.view() {
                    view.paste(text);
                }
                self.report_caret();
            }
            Panel::Bottom => {
                if let Some(command) = self.view().and_then(|view| view.paste_into_terminal(text)) {
                    self.send(command);
                }
            }
            Panel::Lead | Panel::Chat => {
                if let Some(chat) = self.chats.chat_in(self.focus) {
                    chat.paste(text);
                }
            }
            Panel::Projects => {}
        }
    }

    /// Paste what was copied here last.
    pub(crate) fn paste_copied(&mut self) {
        let text = self.clipboard.clone();
        self.on_paste(&text);
    }

    /// Tell the engine what was edited in the document shown, and where its caret is.
    pub(super) fn report_caret(&mut self) {
        for command in self.view().map(WorkspaceView::news).unwrap_or_default() {
            self.send(command);
        }
    }
}

/// `key` with a letter in lower case, Shift among its modifiers when it was held: terminals
/// tell Ctrl+Shift+P in more than one way.
fn plain(key: KeyEvent) -> KeyEvent {
    match key.code {
        KeyCode::Char(c) if c.is_uppercase() && key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => {
            KeyEvent { code: KeyCode::Char(c.to_ascii_lowercase()), modifiers: key.modifiers | KeyModifiers::SHIFT, ..key }
        }
        _ => key,
    }
}

/// The keys that work whatever has the keyboard, a terminal's program too: few, as they
/// are taken from it.
fn everywhere(key: KeyEvent) -> Option<Action> {
    const CTRL_SHIFT: KeyModifiers = KeyModifiers::CONTROL.union(KeyModifiers::SHIFT);
    const ALT_SHIFT: KeyModifiers = KeyModifiers::ALT.union(KeyModifiers::SHIFT);
    let action = match (key.modifiers, key.code) {
        (KeyModifiers::ALT, KeyCode::Left) => Action::MoveFocus(Side::Left),
        (KeyModifiers::ALT, KeyCode::Right) => Action::MoveFocus(Side::Right),
        (KeyModifiers::ALT, KeyCode::Up) => Action::MoveFocus(Side::Up),
        (KeyModifiers::ALT, KeyCode::Down) => Action::MoveFocus(Side::Down),
        (KeyModifiers::ALT, KeyCode::Char(letter)) if let Some(side) = Side::with_letter(letter) => Action::MoveFocus(side),
        (KeyModifiers::ALT, KeyCode::Char(letter)) if let Some(panel) = Panel::with_letter(letter) => Action::GoToPanel(panel),
        (KeyModifiers::ALT, KeyCode::Char(digit @ '1'..='9')) => Action::ShowNumbered(usize::from(digit as u8 - b'0')),
        (KeyModifiers::ALT, KeyCode::Char('x')) => Action::ShowCommands,
        (KeyModifiers::ALT, KeyCode::Char('g')) => Action::ShowLabels,
        (KeyModifiers::ALT, KeyCode::Char('n')) => Action::NewThreadInShown,
        (ALT_SHIFT, KeyCode::Char(letter)) if let Some(side) = Side::with_letter(letter) => Action::MoveEdge(side),
        (ALT_SHIFT, KeyCode::Char('t')) => Action::send(Command::NewTerminalTab),
        (KeyModifiers::CONTROL, KeyCode::PageDown) => Action::StepTab(1),
        (KeyModifiers::CONTROL, KeyCode::PageUp) => Action::StepTab(-1),
        (KeyModifiers::ALT, KeyCode::Char('s')) | (KeyModifiers::CONTROL, KeyCode::Tab) => Action::SwitchThread,
        (KeyModifiers::ALT | KeyModifiers::CONTROL, KeyCode::Char('`')) => Action::Toggle(Panel::Bottom),
        (CTRL_SHIFT, KeyCode::Char('p')) => Action::ShowCommands,
        (CTRL_SHIFT, KeyCode::Char('f')) => Action::FindInFiles,
        (CTRL_SHIFT, KeyCode::Char('e')) => Action::ShowRightTab(RightPanelTab::Explorer),
        (CTRL_SHIFT, KeyCode::Char('g')) => Action::ShowRightTab(RightPanelTab::Changes),
        (CTRL_SHIFT, KeyCode::Char('s')) => Action::send(Command::SaveAll),
        (CTRL_SHIFT, KeyCode::Char('b')) => Action::send(Command::Build { scope: code_code_core::plugin::BuildScope::All, rebuild: false }),
        _ => return None,
    };
    Some(action)
}

/// The keys that work everywhere but in a terminal, whose programs have their own use of
/// them.
fn outside_terminals(key: KeyEvent) -> Option<Action> {
    let held = |modifier: KeyModifiers| key.modifiers.contains(modifier);
    let (ctrl, shift, alt) = (held(KeyModifiers::CONTROL), held(KeyModifiers::SHIFT), held(KeyModifiers::ALT));
    let step = |step: Step| Action::send(Command::ContinueDebugging { step: Some(step) });
    let action = match key.code {
        KeyCode::Char('q') if ctrl => Action::Quit,
        KeyCode::Char('p') if ctrl => Action::GoToFile,
        KeyCode::Char('o') if ctrl => Action::AskForPath(Wanted::Project),
        KeyCode::Char('s') if ctrl => Action::Save,
        KeyCode::Char('w') if ctrl => Action::CloseTab,
        KeyCode::Char('g') if ctrl => Action::GoToLine,
        KeyCode::Char('f') if ctrl => Action::Find,
        KeyCode::Char('n') if ctrl => Action::NewThreadInShown,
        KeyCode::Left if alt && shift => Action::send(Command::NavigateHistory { backward: true }),
        KeyCode::Right if alt && shift => Action::send(Command::NavigateHistory { backward: false }),
        KeyCode::Menu => Action::ShowSelectedMenu,
        KeyCode::F(10) if shift => Action::ShowSelectedMenu,
        KeyCode::F(1) => Action::ShowCommands,
        KeyCode::F(4) if ctrl => Action::CloseTab,
        KeyCode::F(4) => Action::StepSearch(!shift),
        KeyCode::F(5) if ctrl && shift => Action::send(Command::Restart),
        KeyCode::F(5) if ctrl => Action::send(Command::Start { debug: false }),
        KeyCode::F(5) if shift => Action::send(Command::Stop),
        KeyCode::F(5) => Action::send(Command::StartOrContinue),
        KeyCode::F(9) => Action::send(Command::ToggleBreakpointAtCaret),
        KeyCode::F(10) => step(Step::Over),
        KeyCode::F(11) if shift => step(Step::Out),
        KeyCode::F(11) => step(Step::Into),
        KeyCode::F(12) if ctrl => Action::ShowWhere(Places::Implementations),
        KeyCode::F(12) if shift => Action::ShowWhere(Places::References),
        KeyCode::F(12) => Action::GoToDefinition,
        _ => return None,
    };
    Some(action)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pressed(modifiers: KeyModifiers, code: KeyCode) -> Option<Action> {
        everywhere(plain(KeyEvent::new(code, modifiers)))
    }

    #[test]
    fn a_letter_with_alt_goes_to_a_panel_and_a_number_shows_a_project() {
        assert!(matches!(pressed(KeyModifiers::ALT, KeyCode::Char('p')), Some(Action::GoToPanel(Panel::Projects))));
        assert!(matches!(pressed(KeyModifiers::ALT, KeyCode::Char('h')), Some(Action::MoveFocus(Side::Left))));
        assert!(matches!(pressed(KeyModifiers::ALT, KeyCode::Char('3')), Some(Action::ShowNumbered(3))));
        assert!(pressed(KeyModifiers::NONE, KeyCode::Char('p')).is_none());
    }

    #[test]
    fn a_capital_letter_is_the_letter_with_shift() {
        assert!(matches!(pressed(KeyModifiers::ALT, KeyCode::Char('T')), Some(Action::Send(_))));
        assert!(matches!(pressed(KeyModifiers::ALT, KeyCode::Char('L')), Some(Action::MoveEdge(Side::Right))));
        assert!(matches!(pressed(KeyModifiers::ALT, KeyCode::Char('t')), Some(Action::GoToPanel(Panel::Bottom))));
    }
}
