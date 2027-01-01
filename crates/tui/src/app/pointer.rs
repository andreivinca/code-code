//! What the mouse does: clicks on what is drawn, drags of splitters and selections, and
//! the wheel.

use std::time::{Duration, Instant};

use code_code_core::events::TerminalId;
use code_code_core::terminal::SelectionUnit;
use code_code_core::workspace::{Command, Reply, TerminalAction};
use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};

use super::{Action, App};
use crate::layout::{Panel, Splitter};
use crate::overlays::Overlay;
use crate::panels::terminals;
use crate::ui::{Spot, Target};

/// The most time between the presses of a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// How many rows a notch of the wheel scrolls.
const WHEEL_ROWS: isize = 3;

/// What the pointer drags, from where it pressed until it lets go.
#[derive(Clone, Copy)]
pub(super) enum Drag {
    Splitter(Splitter),
    /// A selection in the terminal drawn at the area.
    Terminal(TerminalId, Rect),
    /// The button goes to the terminal's program, drawn at the area.
    Program(TerminalId, Rect),
    /// A selection in the document drawn at the area.
    Text(Rect),
    /// The chat in the panel follows the pointer.
    Chat(Panel),
}

/// A press, and which one it is of a double or triple click.
#[derive(Clone, Copy)]
pub(super) struct Press {
    at: Position,
    when: Instant,
    count: u8,
}

impl App {
    pub(super) fn on_mouse(&mut self, mouse: MouseEvent) {
        self.pointer = Position { x: mouse.column, y: mouse.row };
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => self.press(mouse),
            MouseEventKind::Down(MouseButton::Right) => self.press_right(),
            MouseEventKind::Down(MouseButton::Middle) => self.paste_at_pointer(),
            MouseEventKind::Drag(MouseButton::Left) => self.drag_to(mouse),
            MouseEventKind::Up(MouseButton::Left) => self.release(mouse),
            MouseEventKind::ScrollUp => self.wheel(-1, mouse),
            MouseEventKind::ScrollDown => self.wheel(1, mouse),
            _ => {}
        }
    }

    /// Whether a menu, a palette, a form or a question is open over the panels.
    fn is_covered(&self) -> bool {
        self.overlay.is_some() || !self.prompts.is_empty()
    }

    fn panel_at_pointer(&self) -> Option<Panel> {
        self.layout.panels.iter().find(|(_, area)| area.contains(self.pointer)).map(|(panel, _)| *panel)
    }

    /// How many presses in a row this one is at the same place.
    fn count_press(&mut self) -> u8 {
        let count = match self.last_press {
            Some(last) if last.at == self.pointer && last.when.elapsed() < DOUBLE_CLICK => last.count % 3 + 1,
            _ => 1,
        };
        self.last_press = Some(Press { at: self.pointer, when: Instant::now(), count });
        count
    }

    /// Whether the last press was the second one of a double click.
    pub(super) fn is_double_click(&self) -> bool {
        self.last_press.is_some_and(|press| press.count == 2)
    }

    /// Click at `position` as the mouse does, wherever the pointer is.
    pub(super) fn click_at(&mut self, position: Position) {
        let mouse = |kind: MouseEventKind| MouseEvent { kind, column: position.x, row: position.y, modifiers: KeyModifiers::NONE };
        let pointer = std::mem::replace(&mut self.pointer, position);
        self.last_press = None;
        self.press(mouse(MouseEventKind::Down(MouseButton::Left)));
        self.release(mouse(MouseEventKind::Up(MouseButton::Left)));
        self.last_press = None;
        self.pointer = pointer;
    }

    fn press(&mut self, mouse: MouseEvent) {
        if matches!(self.overlay, Some(Overlay::Labels(_))) {
            self.overlay = None;
        }
        let count = self.count_press();
        if !self.is_covered()
            && let Some(panel) = self.panel_at_pointer()
        {
            self.focus_panel(panel);
            if panel == Panel::Projects {
                self.projects.point(self.pointer.y);
            }
        }
        let Some((target, area)) = self.hits.target(self.pointer) else {
            return;
        };
        match target {
            Target::Does(action) => self.perform(action),
            Target::Is(Spot::Splitter(splitter)) => self.drag = Some(Drag::Splitter(splitter)),
            Target::Is(Spot::Terminal(id)) => self.press_terminal(id, area, mouse, count),
            Target::Is(Spot::Chat(panel)) => {
                self.drag = Some(Drag::Chat(panel));
                self.pass_to_chat(panel, mouse, count);
            }
            Target::Is(Spot::Text) => {
                let action = self.view().and_then(|view| view.press_text(area, mouse, count));
                match action {
                    Some(action) => self.perform(action),
                    None => self.drag = Some(Drag::Text(area)),
                }
                self.report_caret();
            }
        }
    }

    fn press_terminal(&mut self, id: TerminalId, area: Rect, mouse: MouseEvent, count: u8) {
        let mode = self.view().map(|view| terminals::mode_of(&view.handle, id)).unwrap_or_default();
        if let Some(bytes) = terminals::mouse_bytes(mode, mouse, area) {
            self.drag = Some(Drag::Program(id, area));
            return self.send(Command::Terminal { id, action: TerminalAction::Write(bytes) });
        }
        let unit = match count {
            1 => SelectionUnit::Character,
            2 => SelectionUnit::Word,
            _ => SelectionUnit::Line,
        };
        self.drag = Some(Drag::Terminal(id, area));
        self.send(Command::Terminal { id, action: TerminalAction::ClearSelection });
        self.send(Command::Terminal { id, action: TerminalAction::StartSelection { at: terminals::cell_at(area, self.pointer), unit } });
    }

    /// Pass `mouse` to the chat in `panel`; `count` presses came at the same place.
    fn pass_to_chat(&mut self, panel: Panel, mouse: MouseEvent, count: u8) {
        if let Some(chat) = self.chats.chat_in(panel) {
            chat.mouse(mouse, count);
        }
    }

    fn press_right(&mut self) {
        if let Some(Target::Does(action)) = self.hits.menu(self.pointer) {
            self.perform(action);
            return;
        }
        if !self.is_covered() && !self.press_right_in_chat() {
            self.paste_at_pointer();
        }
    }

    /// Whether what the chat at the pointer shows there has a menu, which opens.
    fn press_right_in_chat(&mut self) -> bool {
        let chat = self.panel_at_pointer().and_then(|panel| self.chats.chat_in(panel));
        chat.is_some_and(|chat| chat.press_right(self.pointer))
    }

    /// Paste what was copied here last where the pointer is, in the panels of text.
    fn paste_at_pointer(&mut self) {
        if let Some(panel) = self.panel_at_pointer().filter(|panel| matches!(panel, Panel::Bottom | Panel::Editor | Panel::Lead | Panel::Chat)) {
            self.focus_panel(panel);
            self.paste_copied();
        }
    }

    fn drag_to(&mut self, mouse: MouseEvent) {
        match self.drag {
            Some(Drag::Splitter(splitter)) => {
                let state = self.ide.read().state().clone();
                self.layout.drag(splitter, mouse.column, mouse.row, &mut state.borrow_mut().window);
            }
            Some(Drag::Terminal(id, area)) => {
                let action = TerminalAction::ExtendSelection(terminals::cell_at(area, self.pointer));
                self.send(Command::Terminal { id, action });
            }
            Some(Drag::Program(id, area)) => self.pass_to_program(id, area, mouse),
            Some(Drag::Text(area)) => {
                if let Some(view) = self.view() {
                    view.drag_text(area, mouse);
                }
                self.report_caret();
            }
            Some(Drag::Chat(panel)) => self.pass_to_chat(panel, mouse, 1),
            None => {}
        }
    }

    fn pass_to_program(&mut self, id: TerminalId, area: Rect, mouse: MouseEvent) {
        let mode = self.view().map(|view| terminals::mode_of(&view.handle, id)).unwrap_or_default();
        if let Some(bytes) = terminals::mouse_bytes(mode, mouse, area) {
            self.send(Command::Terminal { id, action: TerminalAction::Write(bytes) });
        }
    }

    fn release(&mut self, mouse: MouseEvent) {
        match self.drag.take() {
            Some(Drag::Splitter(_)) => self.ide.read().persist(),
            Some(Drag::Terminal(id, area)) => self.finish_terminal_selection(id, area),
            Some(Drag::Program(id, area)) => self.pass_to_program(id, area, mouse),
            Some(Drag::Chat(panel)) => self.pass_to_chat(panel, mouse, 1),
            Some(Drag::Text(_)) | None => {}
        }
    }

    /// Copy what was selected in terminal `id`; a double click on a build error goes to it.
    fn finish_terminal_selection(&mut self, id: TerminalId, area: Rect) {
        if self.is_double_click() {
            let row = terminals::cell_at(area, self.pointer).row;
            self.send(Command::Terminal { id, action: TerminalAction::OpenDiagnostic { row } });
        }
        self.send_then(Command::Terminal { id, action: TerminalAction::SelectedText }, |app, reply| {
            if let Reply::Text(Some(text)) = reply {
                app.copy(text);
            }
        });
    }

    /// Scroll what is under the pointer by a notch of the wheel, down for 1, up for -1.
    fn wheel(&mut self, notch: isize, mouse: MouseEvent) {
        let rows = notch * WHEEL_ROWS;
        match &mut self.overlay {
            Some(Overlay::Palette(palette)) => return palette.list.scroll(rows),
            Some(Overlay::Threads(threads)) => return threads.scroll(rows),
            Some(Overlay::Menu(menu)) => return menu.scroll(rows),
            Some(Overlay::Form(form)) => return form.scroll(rows),
            Some(Overlay::Labels(_)) => return,
            None => {}
        }
        if !self.prompts.is_empty() {
            return;
        }
        match self.panel_at_pointer() {
            Some(Panel::Projects) => self.projects.lines.scroll(rows),
            Some(Panel::Right) => {
                let tab = self.ide.read().window().right_panel_tab();
                if let Some(view) = self.view() {
                    view.scroll_right(tab, rows);
                }
            }
            Some(Panel::Editor) => {
                let pointer = self.pointer;
                if let Some(view) = self.view() {
                    view.scroll_text(rows, pointer);
                }
            }
            Some(Panel::Bottom) => self.wheel_bottom(rows, mouse),
            Some(panel @ (Panel::Lead | Panel::Chat)) => {
                if let Some(chat) = self.chats.chat_in(panel) {
                    chat.wheel(rows);
                }
            }
            None if self.pointer.y == self.layout.title.y => self.perform(Action::StepTab(notch)),
            None => {}
        }
    }

    fn wheel_bottom(&mut self, rows: isize, mouse: MouseEvent) {
        let Some((Target::Is(Spot::Terminal(id)), area)) = self.hits.target(self.pointer) else {
            if let Some(view) = self.view() {
                view.debug.scroll(rows);
            }
            return;
        };
        let mode = self.view().map(|view| terminals::mode_of(&view.handle, id)).unwrap_or_default();
        let action = match terminals::wheel_bytes(mode, mouse, area, rows) {
            Some(bytes) => TerminalAction::Write(bytes),
            None => TerminalAction::Scroll(-rows as i32),
        };
        self.send(Command::Terminal { id, action });
    }
}
