//! The Projects panel: the projects of the machine whose Lead shows, then each machine it
//! added, with its projects and machines under it while expanded. A line is left free around
//! each project with its threads, and around each machine, while they all fit.

use agent_chat_model::active::{ActiveDot, DotState, LeadOf};
use agent_chat_tui::{branches, dot, lead_mark};
use code_code_core::Ide;
use code_code_core::ide::{ProjectEntry, ProjectRef};
use code_code_core::machine_name::{HERE, is_under, own_name, reached_through};
use code_code_core::plugin::FOLDER_KIND;
use code_code_core::plugin::icons::KindLook;
use code_code_core::plugin::remote::{Connection, LoadBar, MachineLoad};
use code_code_core::workspace::RunState;
use code_code_tui_kit::theme;
use loft_protocol::ThreadStatus;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};

use super::colors;
use crate::app::Action;
use crate::bars;
use crate::chats::{ChatOf, Chats};
use crate::overlays::MenuOf;
use crate::ui::{ListState, Painter, TextField, text};

/// How many projects have a number: one for each key from 1 to 9.
const NUMBERED: usize = 9;

/// The columns a machine's level is drawn further in than the one that added it.
const INDENT: u16 = 2;

/// The bars of how busy a machine is, from the lowest to the full one.
const LEVELS: [&str; 8] = ["▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];

#[derive(Default)]
pub struct ProjectsPanel {
    pub search: TextField,
    /// Whether the search box has the keyboard, rather than the list.
    pub is_searching: bool,
    /// The lines of the list: its rows and the free lines before some.
    pub lines: ListState,
    selected: usize,
    /// The selected row is to show the next time the list is drawn.
    reveal: bool,
    /// The row of the project or thread shown is to be selected the next time the list is drawn.
    follow_shown: bool,
    /// What the rows drawn last stand for.
    rows: Vec<Row>,
    /// The line of the screen each row that shows is on.
    drawn: Vec<(u16, usize)>,
}

/// Whether a line is left free before a row.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Gap {
    None,
    /// While every row fits with these.
    IfFits,
    Always,
}

struct Row {
    gap: Gap,
    /// How many machines it is under.
    depth: u16,
    what: What,
}

enum What {
    Project(Project),
    /// An active thread of the project over it.
    Thread(Thread),
    Machine(Machine),
    /// Why no project of a machine is listed.
    Nothing(&'static str),
}

struct Project {
    ix: usize,
    /// Its number, from 1, when a key shows it.
    number: Option<usize>,
    reference: ProjectRef,
    name: String,
    kind: String,
    detail: String,
    active: bool,
    /// Whether the row of the thread it shows is under it: only one row reads as selected,
    /// that thread's, else its project's.
    lists_shown_thread: bool,
    run_state: RunState,
    dirty: bool,
    /// Whether it is a copy another machine sent to run its tests on: it has no chat.
    runs_tests: bool,
}

struct Thread {
    of: ChatOf,
    dot: ActiveDot,
    /// Whether the project shown shows it, with the workspace it works in.
    shown: bool,
    /// The lines that lead to it from the thread whose agent started it.
    branch: String,
}

struct Machine {
    name: String,
    label: String,
    connection: Connection,
    mismatched: bool,
    /// How busy it is, once it said.
    load: Option<MachineLoad>,
    /// Whether it measures that again, as the user asked.
    refreshing_load: bool,
    expanded: bool,
    /// How its Lead's threads stand, if any tells something.
    lead: Option<DotState>,
    /// Which kind of machine that Lead is of.
    lead_of: LeadOf,
}

impl ProjectsPanel {
    pub fn key(&mut self, key: KeyEvent) -> Option<Action> {
        if self.is_searching {
            match key.code {
                KeyCode::Esc => {
                    self.search.set("");
                    self.is_searching = false;
                }
                KeyCode::Enter | KeyCode::Down => self.is_searching = false,
                _ => {
                    self.search.key(key);
                }
            }
            return None;
        }
        match key.code {
            KeyCode::Up => self.select(self.selected.saturating_sub(1)),
            KeyCode::Down => self.select(self.selected + 1),
            KeyCode::Home => self.select(0),
            KeyCode::End => self.select(self.rows.len()),
            KeyCode::Char('/') => return Some(Action::SearchProjects),
            KeyCode::Char('+') => return Some(Action::ShowAddMenu),
            KeyCode::Enter | KeyCode::Char(' ') => return self.rows.get(self.selected).and_then(Row::action),
            KeyCode::Delete => match &self.rows.get(self.selected)?.what {
                What::Project(project) => return Some(Action::CloseProject(project.reference.clone())),
                What::Thread(thread) => return Some(Action::CloseThread(thread.of.clone(), thread.dot.id.clone())),
                _ => {}
            },
            KeyCode::Left | KeyCode::Right => {
                if let What::Machine(machine) = &self.rows.get(self.selected)?.what {
                    return Some(Action::ToggleMachine(machine.name.clone()));
                }
            }
            KeyCode::Char('n') => {
                if let What::Project(project) = &self.rows.get(self.selected)?.what {
                    return Some(Action::NewThread(project.reference.clone()));
                }
            }
            _ => {}
        }
        None
    }

    /// Select `row`, or the last one when there are fewer, and have it show.
    fn select(&mut self, row: usize) {
        self.selected = row.min(self.rows.len().saturating_sub(1));
        self.reveal = true;
    }

    /// Select the project or thread shown the next time the list is drawn.
    pub fn select_shown(&mut self) {
        self.follow_shown = true;
    }

    /// Select the row at the line `y` of the screen, if one is there.
    pub fn point(&mut self, y: u16) {
        if let Some((_, row)) = self.drawn.iter().find(|(line, _)| *line == y) {
            self.selected = *row;
            self.follow_shown = false;
        }
    }

    pub fn draw(&mut self, painter: &mut Painter, area: Rect, has_keyboard: bool, ide: &Ide, looks: &[KindLook], chats: &Chats) {
        let header = draw_header(painter, area, has_keyboard, ide);
        painter.button_before(header.right(), header.y, " + ", theme::FOREGROUND, Action::ShowAddMenu);
        if area.height < 3 {
            return;
        }
        let search = Rect { y: area.y + 1, height: 1, x: area.x + 1, width: area.width.saturating_sub(2) };
        self.search.placeholder = "Search projects (/)".into();
        self.search.draw(painter, search, has_keyboard && self.is_searching);
        painter.hits.add(search, Action::SearchProjects);
        self.rows = Vec::new();
        let root = ide.lead_machine().map(|machine| machine.name());
        self.add_level(ide, chats, root.as_deref(), 0);
        if std::mem::take(&mut self.follow_shown) {
            self.select(self.rows.iter().rposition(Row::is_shown).unwrap_or_default());
        }
        let body = Rect { y: area.y + 3, height: area.height - 3, ..area };
        let lines = lines_of(&self.rows, usize::from(body.height));
        self.selected = self.selected.min(self.rows.len().saturating_sub(1));
        if std::mem::take(&mut self.reveal) {
            self.lines.select(lines.iter().position(|line| *line == Line::Row(self.selected)).unwrap_or_default());
        }
        let shown = self.lines.visible(lines.len(), body.height);
        painter.scrollbar(body, shown.start, lines.len());
        self.drawn.clear();
        for (line, y) in lines[shown].iter().zip(body.y..) {
            let area = Rect { y, height: 1, width: body.width - 1, ..body };
            match *line {
                Line::Row(ix) => {
                    let selected = has_keyboard && !self.is_searching && self.selected == ix;
                    self.rows[ix].draw(painter, area, selected, looks);
                    self.drawn.push((y, ix));
                }
                Line::Before(ix) => self.rows[ix].draw_level(painter, area),
            }
        }
    }

    /// Add the rows of `machine` (`None` for this one): its projects, then the machines it
    /// added, each with its own while expanded, or while searching finds projects in it.
    fn add_level(&mut self, ide: &Ide, chats: &Chats, machine: Option<&str>, depth: u16) {
        let view = ide.projects_view();
        let searching = !view.search.trim().is_empty();
        let root = ide.lead_machine().map(|machine| machine.name());
        let shows = |ix: usize| view.shows_project(&ide.projects()[ix], root.as_deref());
        let before = self.rows.len();
        let numbered = numbered_projects(ide);
        for (ix, project) in ide.projects().iter().enumerate().filter(|(ix, project)| project.is_on(machine) && shows(*ix)) {
            let handle = project.handle(ide.frontend());
            let state = handle.as_ref().map(|handle| handle.read());
            let threads = chats.of_project(project);
            let of = ChatOf::Project(project.reference());
            let active = ide.active() == Some(ix);
            let shown = ide.selected_thread().filter(|_| active);
            let is_shown = |thread: &ActiveDot| shown == Some(thread.id.0.as_str());
            let project = Project {
                ix,
                number: numbered.iter().position(|numbered| *numbered == ix).map(|at| at + 1),
                reference: project.reference(),
                name: project.name().to_string(),
                kind: project.kind().to_string(),
                detail: project.tests_of().map_or_else(|| project.detail().to_string(), |of| of.origin()),
                active,
                lists_shown_thread: threads.iter().any(is_shown),
                run_state: state.as_ref().map_or(RunState::Idle, |state| state.run_state()),
                dirty: state.as_ref().is_some_and(|state| state.dirty_count() > 0),
                runs_tests: project.tests_of().is_some(),
            };
            // The first project is right under its machine.
            let gap = match self.rows.len() > before {
                true => Gap::IfFits,
                false => Gap::None,
            };
            self.rows.push(Row { gap, depth, what: What::Project(project) });
            let listed = branches::listed(threads, false, |dot| (&dot.id, dot.started_by.as_ref()));
            self.rows.extend(listed.into_iter().map(|(branch, dot)| Row { gap: Gap::None, depth, what: What::Thread(Thread { of: of.clone(), shown: is_shown(&dot), dot, branch }) }));
        }
        if self.rows.len() == before && !searching {
            let connection = match machine {
                Some(name) => ide.machine(name).map(|machine| machine.connection()),
                None => ide.core().map(|core| core.connection()),
            };
            let why = match connection {
                None | Some(Connection::Online) => "No projects open",
                Some(Connection::Idle | Connection::Connecting) => "Connecting…",
                Some(Connection::Offline(_)) => "Cannot be reached",
            };
            self.rows.push(Row { gap: Gap::None, depth, what: What::Nothing(why) });
        }
        for entry in ide.machines().iter().filter(|entry| reached_through(&entry.name()) == machine) {
            let name = entry.name();
            let finds = || ide.projects().iter().enumerate().any(|(ix, project)| is_under(project.machine().as_deref(), Some(&name)) && shows(ix));
            if searching && !finds() {
                continue;
            }
            let expanded = searching || view.is_expanded(&name);
            let machine = Machine { label: entry.label(), connection: entry.machine().connection(), mismatched: entry.machine().mismatch().is_some(), load: entry.machine().load(), refreshing_load: entry.machine().is_refreshing_load(), expanded, lead: chats.lead_state(&Some(name.clone())), lead_of: LeadOf::of(ide.is_known_test_machine(Some(&name))), name: name.clone() };
            self.rows.push(Row { gap: Gap::Always, depth, what: What::Machine(machine) });
            if expanded {
                self.add_level(ide, chats, Some(&name), depth + 1);
            }
        }
    }
}

impl Row {
    /// What choosing it does.
    fn action(&self) -> Option<Action> {
        match &self.what {
            What::Project(project) => Some(Action::ShowProject(project.ix)),
            What::Thread(thread) => Some(Action::ShowThread(thread.of.clone(), thread.dot.id.clone())),
            What::Machine(machine) => Some(Action::ToggleMachine(machine.name.clone())),
            What::Nothing(_) => None,
        }
    }

    /// Whether it is the project shown, or the thread the project shown shows.
    fn is_shown(&self) -> bool {
        match &self.what {
            What::Project(project) => project.active,
            What::Thread(thread) => thread.shown,
            What::Machine(_) | What::Nothing(_) => false,
        }
    }

    fn draw(&self, painter: &mut Painter, line: Rect, selected: bool, looks: &[KindLook]) {
        let at = Rect { x: line.x + 1 + self.depth * INDENT, width: line.width.saturating_sub(1 + self.depth * INDENT), ..line };
        if selected {
            painter.select_row(line);
        } else if let Some(background) = self.background(painter.is_hovered(line)) {
            painter.fill(line, background);
        }
        match &self.what {
            What::Project(project) => project.draw(painter, line, at, looks, selected),
            What::Thread(thread) => thread.draw(painter, line, at, selected),
            What::Machine(machine) => machine.draw(painter, line, at),
            What::Nothing(why) => {
                painter.text(at.x, at.y, at.width, why, theme::MUTED);
            }
        }
        self.draw_level(painter, line);
    }

    /// The background of its line while it is not selected.
    fn background(&self, hovered: bool) -> Option<Color> {
        match (&self.what, hovered) {
            (What::Project(project), _) if project.active && !project.lists_shown_thread => Some(theme::ACTIVE),
            (What::Thread(thread), _) if thread.shown => Some(theme::ACTIVE),
            (What::Nothing(_), _) | (_, false) => None,
            (_, true) => Some(theme::HOVER),
        }
    }

    /// Draw the lines down from the machines it is under.
    fn draw_level(&self, painter: &mut Painter, line: Rect) {
        for level in 0..self.depth {
            painter.text(line.x + 1 + level * INDENT, line.y, 1, "│", theme::BORDER);
        }
    }
}

impl Project {
    fn draw(&self, painter: &mut Painter, line: Rect, at: Rect, looks: &[KindLook], selected: bool) {
        if let Some(number) = self.number {
            let color = match selected {
                true => theme::FOREGROUND,
                false => theme::MUTED,
            };
            painter.text(line.x, line.y, 1, &number.to_string(), color);
        }
        let menu = Action::ShowMenu(MenuOf::Project(self.ix), Position { x: at.x + 3, y: line.y + 1 });
        painter.hits.add_with_menu(line, Action::ShowProject(self.ix), menu);
        let folder = match (self.runs_tests, self.active) {
            (true, _) => "🧪",
            (false, true) => "📂",
            (false, false) => "📁",
        };
        painter.text(at.x, at.y, 2, folder, colors::FOLDER);
        let name = match self.active {
            true => Style::new().fg(theme::BRIGHT).add_modifier(Modifier::BOLD),
            false => Style::new().fg(theme::FOREGROUND).add_modifier(Modifier::BOLD),
        };
        let right = self.draw_end(painter, line, selected || painter.is_hovered(line));
        let x = at.x + 3;
        let mut end = x + painter.text(x, line.y, right.saturating_sub(x), &self.name, name);
        if self.dirty {
            end += painter.text(end, line.y, right.saturating_sub(end), "*", theme::WARNING);
        }
        if let Some((mark, color)) = kind_mark(&self.kind, looks) {
            end += painter.text(end, line.y, right.saturating_sub(end), &format!(" {mark}"), color);
        }
        let room = right.saturating_sub(end + 2);
        if room > 3 {
            painter.text_before(right, line.y, &text::fit(&self.detail, usize::from(room)), theme::MUTED);
        }
    }

    /// Draw what is at the end of its row: what runs, and the button that starts a thread
    /// while the user is `on_it`, when it has a chat; the column it starts at.
    fn draw_end(&self, painter: &mut Painter, line: Rect, on_it: bool) -> u16 {
        let mut right = line.right() - 1;
        if on_it && !self.runs_tests {
            right = painter.button_before(line.right(), line.y, " + ", theme::FOREGROUND, Action::NewThread(self.reference.clone()));
        }
        match self.run_state {
            RunState::Running => painter.text_before(right, line.y, " ▶ Running", theme::RUNNING),
            RunState::Building => painter.text_before(right, line.y, " ● Building", theme::BUSY),
            RunState::Idle => right,
        }
    }
}

impl Thread {
    fn draw(&self, painter: &mut Painter, line: Rect, at: Rect, selected: bool) {
        let menu = Action::ShowMenu(MenuOf::Thread(self.of.clone(), self.dot.id.clone()), Position { x: at.x + 3, y: line.y + 1 });
        painter.hits.add_with_menu(line, Action::ShowThread(self.of.clone(), self.dot.id.clone()), menu);
        let (mark, color) = dot(self.dot.state);
        let start = at.x + 3;
        let dot_at = start + painter.text(start, at.y, line.right().saturating_sub(start + 3), &self.branch, theme::FAINT);
        painter.text(dot_at, at.y, 1, mark, color);
        let mut right = line.right();
        if selected || painter.is_hovered(line) {
            right = painter.button_before(right, line.y, " × ", theme::MUTED, Action::CloseThread(self.of.clone(), self.dot.id.clone()));
        }
        let x = dot_at + 2;
        if let Some(word) = self.dot.state.word() {
            // The dot's color tells it too: the title comes first, unless the user is needed.
            let is_needed = matches!(self.dot.state.status, ThreadStatus::WaitingApproval | ThreadStatus::Error);
            let fits = usize::from(x) + text::width(&self.dot.title) + text::width(word) + 2 <= usize::from(right);
            if is_needed || fits {
                right = painter.text_before(right, line.y, &format!(" {word} "), color);
            }
        }
        let title = match self.shown || selected {
            true => theme::BRIGHT,
            false => theme::MUTED,
        };
        painter.text(x, line.y, right.saturating_sub(x), &self.dot.title, title);
    }
}

impl Machine {
    fn draw(&self, painter: &mut Painter, line: Rect, at: Rect) {
        let menu = Action::ShowMenu(MenuOf::Machine(self.name.clone()), Position { x: at.x + 4, y: line.y + 1 });
        painter.hits.add_with_menu(line, Action::ToggleMachine(self.name.clone()), menu);
        let (light, color) = match self.connection {
            Connection::Online => ("●", theme::RUNNING),
            Connection::Connecting => ("◌", theme::WARNING),
            Connection::Idle => ("○", theme::MUTED),
            Connection::Offline(_) => ("○", theme::ERROR),
        };
        let arrow = match self.expanded {
            true => "▾",
            false => "▸",
        };
        painter.text(at.x, at.y, 1, arrow, theme::MUTED);
        let mark = at.x + 2;
        let x = 1 + match self.load {
            Some(load) => draw_load(painter, mark, line.y, &self.name, load, self.refreshing_load),
            None => mark + painter.text(mark, line.y, 1, "▣", theme::MUTED),
        };
        let open = Action::ShowMenu(MenuOf::Open(Some(self.name.clone())), Position { x: line.right().saturating_sub(3), y: line.y + 1 });
        let mut right = painter.button_before(line.right(), line.y, " + ", theme::FOREGROUND, open);
        let (crown, its_color) = lead_mark(self.lead_of);
        let crown_color = match self.lead.map(|state| dot(state).1) {
            None | Some(theme::MUTED) => its_color,
            Some(color) => color,
        };
        right = painter.button_before(right, line.y, &format!(" {crown}"), crown_color, Action::ShowLead(Some(self.name.clone())));
        if matches!(self.connection, Connection::Offline(_)) {
            right = painter.button_before(right, line.y, " Reconnect ", theme::ACCENT, Action::ConnectMachine(self.name.clone()));
        }
        if self.mismatched {
            right = painter.text_before(right, line.y, " Other version", theme::WARNING);
        }
        let mut end = x + painter.text(x, line.y, right.saturating_sub(x + 2), &self.label, Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD));
        end += 1 + painter.text(end + 1, line.y, 1, light, color);
        let address = own_name(&self.name);
        if address != self.label && right > end + text::width(address) as u16 + 1 {
            end += 1 + painter.text(end + 1, line.y, right - end - 1, address, theme::MUTED);
        }
        let rule = usize::from(right.saturating_sub(end + 1));
        painter.text(end + 1, line.y, rule as u16, &"─".repeat(rule), theme::BORDER);
    }
}

/// Draw the panel's header: how busy the machine whose projects come first is, once it said,
/// then the title.
fn draw_header(painter: &mut Painter, area: Rect, has_keyboard: bool, ide: &Ide) -> Rect {
    let name = ide.lead_machine().map_or_else(|| HERE.to_string(), |machine| machine.name());
    let machine = ide.machine(&name);
    let Some((load, refreshing)) = machine.and_then(|machine| Some((machine.load()?, machine.is_refreshing_load()))) else {
        return bars::header(painter, area, &title(ide), has_keyboard);
    };
    let taken = load.bars().count() as u16 + 1;
    let header = bars::header_after(painter, area, taken, &title(ide), has_keyboard);
    draw_load(painter, header.x + 1, header.y, &name, load, refreshing);
    header
}

/// Draw the bars of `load`, how busy `machine` is, on the line `y`, from the column `x`, which
/// measure it again when clicked, and are dots until that is done (`refreshing`); the column
/// they end at.
fn draw_load(painter: &mut Painter, x: u16, y: u16, machine: &str, load: MachineLoad, refreshing: bool) -> u16 {
    load.bars().fold(x, |x, bar| {
        let (mark, color) = match (refreshing, bar.is_high()) {
            (true, _) => ("·", theme::ACCENT),
            (false, true) => (level(bar), theme::ERROR),
            (false, false) => (level(bar), theme::MUTED),
        };
        x + painter.button(x, y, mark, color, Action::RefreshLoad(machine.to_owned()))
    })
}

/// The character that shows how much of `bar` is used.
fn level(bar: LoadBar) -> &'static str {
    LEVELS[usize::from(bar.percent) * (LEVELS.len() - 1) / 100]
}

/// A line of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Line {
    Row(usize),
    /// The free one before this row.
    Before(usize),
}

/// The projects a key shows by their number, the first one's first, by where they are in the
/// engine's list: those of the machine of the project shown, or else of the one whose
/// projects are listed first.
pub fn numbered_projects(ide: &Ide) -> Vec<usize> {
    let view = ide.projects_view();
    let root = ide.lead_machine().map(|machine| machine.name());
    let shows = |project: &ProjectEntry| view.shows_project(project, root.as_deref());
    let shown = ide.active().map(|ix| &ide.projects()[ix]).filter(|project| shows(project));
    let machine = shown.map_or(root.clone(), ProjectEntry::machine);
    let own = ide.projects().iter().enumerate().filter(|(_, project)| project.is_on(machine.as_deref()) && shows(project));
    own.map(|(ix, _)| ix).take(NUMBERED).collect()
}

/// The lines that show `rows`, with the free ones around projects only when all fit `height`.
fn lines_of(rows: &[Row], height: usize) -> Vec<Line> {
    let gaps = rows.iter().skip(1).filter(|row| row.gap != Gap::None).count();
    let fits = rows.len() + gaps <= height;
    let mut lines = Vec::new();
    for (ix, row) in rows.iter().enumerate() {
        let is_apart = row.gap == Gap::Always || (row.gap == Gap::IfFits && fits);
        if ix > 0 && is_apart {
            lines.push(Line::Before(ix));
        }
        lines.push(Line::Row(ix));
    }
    lines
}

/// The panel's title, which says whose projects come first when there are several machines.
fn title(ide: &Ide) -> String {
    let machine = ide.lead_machine().map(|machine| machine.name());
    match (machine, ide.machines().is_empty()) {
        (Some(machine), _) => format!("Projects · {machine}"),
        (None, false) => "Projects · this machine".into(),
        (None, true) => "Projects".into(),
    }
}

/// The two letters that stand for the icon of the projects of `kind`, and its color; `None`
/// for a plain folder.
fn kind_mark(kind: &str, looks: &[KindLook]) -> Option<(String, Color)> {
    let color = looks.iter().find(|look| look.kind == kind).and_then(|look| look.color).map_or(theme::ACCENT, theme::rgb);
    let mark = match kind {
        FOLDER_KIND => return None,
        "dotnet" => "C#".into(),
        "nodejs" => "JS".into(),
        "rust" => "Rs".into(),
        "sql" => "DB".into(),
        other => {
            let mut letters = other.chars();
            letters.next().into_iter().flat_map(char::to_uppercase).chain(letters.next()).collect()
        }
    };
    Some((mark, color))
}

#[cfg(test)]
mod tests {
    use agent_chat_model::active::ActiveThread;

    use super::*;

    /// The row of a project, shown when `active`, over the row of the thread it shows or not.
    fn project_row(active: bool, lists_shown_thread: bool) -> Row {
        let project = Project {
            ix: 0,
            number: None,
            reference: ProjectRef { path: "/app".into(), machine: None },
            name: "app".into(),
            kind: FOLDER_KIND.into(),
            detail: String::new(),
            active,
            lists_shown_thread,
            run_state: RunState::Idle,
            dirty: false,
            runs_tests: false,
        };
        Row { gap: Gap::None, depth: 0, what: What::Project(project) }
    }

    /// The row of a thread of the project shown, which shows it when `shown`.
    fn thread_row(shown: bool) -> Row {
        let thread: loft_protocol::Thread = serde_json::from_value(serde_json::json!({
            "id": "t", "project_id": "p", "title": "t", "harness": "claude", "cwd": "/app",
            "model": null, "permission_mode": null, "native_session_id": null,
            "status": "idle", "created_at_ms": 0, "updated_at_ms": 0,
        }))
        .unwrap();
        let active = ActiveThread { id: thread.id.clone(), unread: false, touched_at_ms: 0 };
        let dot = ActiveDot::of(&active, &thread, None);
        let of = ChatOf::Project(ProjectRef { path: "/app".into(), machine: None });
        Row { gap: Gap::None, depth: 0, what: What::Thread(Thread { of, dot, shown, branch: String::new() }) }
    }

    #[test]
    fn only_the_row_of_the_thread_shown_reads_as_selected() {
        assert_eq!(project_row(true, true).background(false), None);
        assert_eq!(thread_row(true).background(false), Some(theme::ACTIVE));
        assert_eq!(project_row(true, false).background(false), Some(theme::ACTIVE));
        assert_eq!(thread_row(false).background(false), None);
        assert_eq!(project_row(true, true).background(true), Some(theme::HOVER));
    }

    #[test]
    fn a_bar_is_as_high_as_what_is_used() {
        assert_eq!([0, 50, 99, 100].map(|percent| level(LoadBar { name: "CPU", percent, usage: None })), ["▁", "▄", "▇", "█"]);
    }

    #[test]
    fn projects_stand_apart_while_they_fit_and_machines_always() {
        let row = |gap: Gap| Row { gap, depth: 0, what: What::Nothing("") };
        let rows = [row(Gap::None), row(Gap::IfFits), row(Gap::Always)];
        assert_eq!(lines_of(&rows, 5), [Line::Row(0), Line::Before(1), Line::Row(1), Line::Before(2), Line::Row(2)]);
        assert_eq!(lines_of(&rows, 4), [Line::Row(0), Line::Row(1), Line::Before(2), Line::Row(2)]);
    }
}
