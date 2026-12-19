//! The keys that switch projects from anywhere in the window: Alt with a number shows
//! that project of a machine, Alt+Up and Alt+Down choose the machine. The Projects panel
//! numbers the machine's projects while Alt is held alone.

use gpui_kit::*;

use super::Shell;

gpui_kit::actions!(code_code, [PreviousMachine, NextMachine]);

/// Show the project with this number (from 1) of the machine chosen.
#[derive(Clone, Debug, PartialEq, gpui_kit::Action)]
#[action(namespace = code_code, no_json)]
pub struct ShowNumberedProject(pub usize);

/// The keys of [`ShowNumberedProject`], the one of number 1 first.
pub(super) const NUMBER_KEYS: [&str; 9] = ["alt-1", "alt-2", "alt-3", "alt-4", "alt-5", "alt-6", "alt-7", "alt-8", "alt-9"];

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("alt-up", PreviousMachine, None), KeyBinding::new("alt-down", NextMachine, None)]);
    cx.bind_keys(NUMBER_KEYS.iter().enumerate().map(|(at, keys)| KeyBinding::new(keys, ShowNumberedProject(at + 1), None)));
}

impl Shell {
    /// Route the keys that switch projects to the Projects panel, and tell it whether Alt
    /// is held alone. The panel reads the shell to list its projects, so the listeners
    /// run outside an update of the shell.
    pub(super) fn handle_project_keys(&self, root: Div, cx: &mut Context<Self>) -> Div {
        let (previous, next, numbered, modifiers) = (self.projects.clone(), self.projects.clone(), self.projects.clone(), self.projects.clone());
        let shell = cx.weak_entity();
        root.on_action(move |_: &PreviousMachine, _, cx| {
            previous.update(cx, |panel, cx| panel.step_machine(-1, cx));
        })
        .on_action(move |_: &NextMachine, _, cx| {
            next.update(cx, |panel, cx| panel.step_machine(1, cx));
        })
        .on_action(move |project: &ShowNumberedProject, window, cx| {
            if let Some(ix) = numbered.update(cx, |panel, cx| panel.numbered_project(project.0, cx)) {
                let _ = shell.update(cx, |shell, cx| shell.activate_focused(ix, window, cx));
            }
        })
        .on_modifiers_changed(move |event: &ModifiersChangedEvent, _, cx| {
            let held = event.modifiers == Modifiers::alt();
            modifiers.update(cx, |panel, cx| panel.hold_alt(held, cx));
        })
    }

    /// Show the project at `ix` and focus its view: a key leaves the focus in the view it
    /// hid, where no later key (nor Alt let go) reaches the window's listeners.
    fn activate_focused(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.show_project(ix, window, cx);
        if let Some(view) = self.current_view() {
            view.update(cx, |view, cx| view.focus_default(window, cx));
        }
    }
}
