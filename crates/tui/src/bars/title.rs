//! The title bar: the main menu, the switch between the active threads, the tabs of the open documents, and the run toolbar.

use code_code_core::git::ChangeKind;
use code_code_core::plugin::RunMenu;
use code_code_core::workspace::{Command, Content, Document, RunState, Step, WorkspaceState};
use code_code_tui_kit::theme;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};

use crate::app::Action;
use crate::bars::ThreadSwitch;
use crate::overlays::MenuOf;
use crate::ui::{Painter, text};

/// The widest the chip that says what runs gets.
const MAX_CHIP: usize = 36;

const NAME: &str = "code-code ";

pub struct TitleBar<'a> {
    pub area: Rect,
    /// Where the left column's panels end, and the tabs start.
    pub column_end: u16,
    pub state: &'a dyn WorkspaceState,
    pub switch: Option<ThreadSwitch>,
}

pub fn draw(painter: &mut Painter, bar: &TitleBar) {
    let area = bar.area;
    painter.fill(area, theme::TITLE_BAR);
    let menu = Action::ShowMenu(MenuOf::Main, Position { x: area.x, y: area.y + 1 });
    let used = painter.button(area.x, area.y, " ☰ ", theme::FOREGROUND, menu);
    let name = Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD);
    let after_menu = area.x + used;
    let draw_switch = |painter: &mut Painter, right: u16, room: u16| match &bar.switch {
        Some(switch) => switch.draw(painter, right, area.y, room),
        None => right,
    };
    // The switch is over the left column, whose narrow panels leave no room for the name;
    // with every panel of the column hidden, before the run toolbar.
    let column_end = bar.column_end.min(area.right());
    if column_end > after_menu {
        let switch = draw_switch(painter, column_end, column_end - after_menu);
        if switch >= after_menu + NAME.len() as u16 {
            painter.text(after_menu, area.y, NAME.len() as u16, NAME, name);
        }
        let start = (column_end + 1).min(area.right());
        let toolbar = draw_toolbar(painter, area, start, bar.state);
        return draw_tabs(painter, Rect { x: start, width: toolbar.saturating_sub(start), ..area }, bar.state);
    }
    let start = after_menu + painter.text(after_menu, area.y, NAME.len() as u16, NAME, name);
    let toolbar = draw_toolbar(painter, area, start, bar.state);
    let switch = draw_switch(painter, toolbar.saturating_sub(1), (toolbar.saturating_sub(start + 1)) / 2);
    draw_tabs(painter, Rect { x: start, width: switch.saturating_sub(start), ..area }, bar.state);
}

/// Draw the run toolbar at the end of `area`, not before `start`; the column it starts at.
fn draw_toolbar(painter: &mut Painter, area: Rect, start: u16, state: &dyn WorkspaceState) -> u16 {
    let Some(menu) = state.run_menu() else {
        return area.right();
    };
    let send = |command: Command| Action::send(command);
    let step = |step: Step| Action::send(Command::ContinueDebugging { step: Some(step) });
    let (running, stopping) = (Style::new().fg(theme::RUNNING), Style::new().fg(theme::ERROR));
    let enabled = Style::new().fg(theme::FOREGROUND);
    let mut buttons: Vec<(&str, Style, Action)> = Vec::new();
    if state.run_state() == RunState::Idle && !state.is_debugging() {
        buttons.push((" ▷ ", running, send(Command::Start { debug: false })));
        buttons.push((" ▶ Debug ", running, send(Command::StartOrContinue)));
    } else {
        if state.is_paused() {
            buttons.push((" ▶ ", running, send(Command::StartOrContinue)));
            buttons.push((" ↷ ", enabled, step(Step::Over)));
            buttons.push((" ↓ ", enabled, step(Step::Into)));
            buttons.push((" ↑ ", enabled, step(Step::Out)));
        } else if state.is_debugging() {
            buttons.push((" ‖ ", enabled, send(Command::PauseDebugging)));
        }
        buttons.push((" ↻ ", enabled, send(Command::Restart)));
        buttons.push((" ■ ", stopping, send(Command::Stop)));
    }
    let mut right = area.right();
    for (label, style, action) in buttons.into_iter().rev() {
        if right.saturating_sub(text::width(label) as u16) <= start {
            return right;
        }
        right = painter.button_before(right, area.y, label, style, action);
    }
    draw_chip(painter, area, start, right, &menu, state.run_state())
}

/// Draw what F5 starts and how, whose menu chooses them, before column `right`.
fn draw_chip(painter: &mut Painter, area: Rect, start: u16, right: u16, menu: &RunMenu, run_state: RunState) -> u16 {
    let says = match run_state {
        RunState::Building => "Building…".to_string(),
        _ => format!("{} · {}", menu.label, menu.detail),
    };
    let chip = format!(" {} ▾ ", text::fit(&says, MAX_CHIP));
    let x = right.saturating_sub(text::width(&chip) as u16);
    // The tabs keep a little room.
    if x < start + 20 {
        return right;
    }
    let action = Action::ShowMenu(MenuOf::Run, Position { x, y: area.y + 1 });
    painter.button(x, area.y, &chip, Style::new().fg(theme::FOREGROUND).bg(theme::ACTIVE), action);
    x
}

/// A tab of a document, as wide as it is drawn.
struct Tab<'a> {
    document: &'a Document,
    title: String,
    width: u16,
}

impl<'a> Tab<'a> {
    fn of(document: &'a Document) -> Self {
        let title = format!(" {} ", document.title);
        Self { document, width: text::width(&title) as u16 + 2, title }
    }

    /// The color of its title: of its change, for a file's changes.
    fn color(&self, active: bool) -> ratatui::style::Color {
        match self.document.content() {
            Content::Diff { change, .. } => crate::panels::changes::color_of(change.kind),
            _ if active => theme::BRIGHT,
            _ => theme::MUTED,
        }
    }
}

/// Draw the documents' tabs in `area`: from the first one that lets the active one show.
fn draw_tabs(painter: &mut Painter, area: Rect, state: &dyn WorkspaceState) {
    let tabs: Vec<Tab> = state.docs().iter().map(Tab::of).collect();
    let active = state.docs().active_index().unwrap_or_default();
    let mut first = active.min(tabs.len());
    let mut used = tabs.get(first).map_or(0, |tab| tab.width);
    while first > 0 && used + tabs[first - 1].width <= area.width.saturating_sub(4) {
        first -= 1;
        used += tabs[first].width;
    }
    let mut x = area.x;
    if first > 0 {
        x += painter.button(x, area.y, "‹ ", theme::MUTED, Action::StepTab(-1));
    }
    for (ix, tab) in tabs.iter().enumerate().skip(first) {
        if x + tab.width + 2 > area.right() {
            painter.button(x, area.y, " ›", theme::MUTED, Action::StepTab(1));
            return;
        }
        draw_tab(painter, Rect { x, width: tab.width, ..area }, tab, ix, ix == active);
        x += tab.width;
    }
}

fn draw_tab(painter: &mut Painter, area: Rect, tab: &Tab, ix: usize, active: bool) {
    let hovered = painter.is_hovered(area);
    let background = match (active, hovered) {
        (true, _) => theme::BACKGROUND,
        (false, true) => theme::HOVER,
        (false, false) => theme::TITLE_BAR,
    };
    painter.fill(area, background);
    let mut style = Style::new().fg(tab.color(active));
    if matches!(tab.document.content(), Content::Diff { change, .. } if change.kind == ChangeKind::Deleted) {
        style = style.add_modifier(Modifier::CROSSED_OUT);
    }
    if active {
        style = style.add_modifier(Modifier::BOLD);
    }
    painter.text(area.x, area.y, area.width, &tab.title, style);
    let id = tab.document.id();
    let select = Action::send(Command::ActivateDocument { ix, focus: true });
    painter.hits.add_with_menu(area, select, Action::ShowMenu(MenuOf::Document(id), Position { x: area.x, y: area.y + 1 }));
    let mark = match (tab.document.is_dirty(), hovered || active) {
        (true, _) if !hovered => "● ",
        (_, true) => "× ",
        _ => "  ",
    };
    painter.button(area.right() - 2, area.y, mark, theme::MUTED, Action::CloseDocument(id));
}
