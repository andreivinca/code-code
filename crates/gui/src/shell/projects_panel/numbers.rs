//! Picking a project by its number with the keyboard: while Alt is held alone, the
//! projects of one machine show their numbers in their tiles, Alt+Up and Alt+Down move
//! to the machine before or after it in the tree, and Alt with a number shows that project.

use gpui_kit::*;

use super::super::project_keys::NUMBER_KEYS;
use super::ProjectsPanel;
use super::tree::{Level, Tree};

/// How many projects of a machine have a number: one for each key that shows one.
const NUMBERED: usize = NUMBER_KEYS.len();

/// The machine whose projects show their numbers, while Alt is held alone.
pub(super) struct Numbered {
    /// The machine; `None` for this one.
    machine: Option<String>,
}

impl Numbered {
    /// Whether the projects of `machine` (`None` for this one) show their numbers.
    pub(super) fn numbers(&self, machine: Option<&str>) -> bool {
        self.machine.as_deref() == machine
    }
}

/// The number a project at `position` of its machine's projects shows, when it has one.
pub(super) fn number_of(position: usize) -> Option<usize> {
    (position < NUMBERED).then_some(position + 1)
}

impl ProjectsPanel {
    /// Number the projects of the machine of the project shown, or of the tree's root,
    /// while Alt is `held` alone; stop numbering them once it is not.
    pub(in crate::shell) fn hold_alt(&mut self, held: bool, cx: &mut Context<Self>) {
        if held == self.numbered.is_some() {
            return;
        }
        self.numbered = held.then(|| self.first_numbered(cx));
        cx.notify();
    }

    /// Number the projects of the machine `step` places after the one numbered now in the
    /// tree's order (before it, for a negative `step`), going round at the ends. A machine
    /// collapsed is expanded, to show its projects.
    pub(in crate::shell) fn step_machine(&mut self, step: isize, cx: &mut Context<Self>) {
        let numbered = self.numbered.take().unwrap_or_else(|| self.first_numbered(cx));
        let machines = self.with_level(cx, |level| level.machines());
        let at = machines.iter().position(|machine| *machine == numbered.machine).unwrap_or(0);
        let machine = machines[(at as isize + step).rem_euclid(machines.len() as isize) as usize].clone();
        if let Some(name) = &machine {
            self.change_view(|view| view.expand(name));
        }
        self.numbered = Some(Numbered { machine });
        cx.notify();
    }

    /// The index in the engine's list of the project numbered `number` on the machine
    /// numbered now (that of the project shown, when Alt was not seen held).
    pub(in crate::shell) fn numbered_project(&self, number: usize, cx: &mut Context<Self>) -> Option<usize> {
        let machine = match &self.numbered {
            Some(numbered) => numbered.machine.clone(),
            None => self.first_numbered(cx).machine,
        };
        let position = number.checked_sub(1).filter(|position| number_of(*position).is_some())?;
        self.with_level(cx, |level| level.of(machine.as_deref())?.own.get(position).map(|row| row.ix))
    }

    /// The machine numbered first: that of the project shown when the tree shows its
    /// projects, else the tree's root.
    fn first_numbered(&self, cx: &mut Context<Self>) -> Numbered {
        let machine = self.with_level(cx, |level| level.active_machine().unwrap_or_else(|| level.machine.map(str::to_string)));
        Numbered { machine }
    }

    /// What `read` reads of the tree's root level, as the list shows it now.
    pub(super) fn with_level<R>(&self, cx: &mut Context<Self>, read: impl FnOnce(&Level) -> R) -> R {
        let view = self.view();
        let machines = self.machines();
        let lead = self.lead_machine();
        let shown = self.rows(&view, lead.as_deref(), cx);
        let tree = Tree { view: &view, machines: &machines, lead: lead.as_deref(), shell: &self.shell, panel: cx.entity().downgrade(), threads: &self.threads, numbered: None, chosen: None };
        read(&tree.level(lead.as_deref(), shown))
    }
}
