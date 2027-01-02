//! A menu at the pointer or under the button that opened it.

use std::path::Path;
use std::rc::Rc;

use code_code_core::Ide;
use code_code_core::events::DocumentId;
use code_code_core::explorer::{self, NodeKind};
use code_code_core::git::ChangeKind;
use code_code_core::ide::test_machine_label;
use code_code_core::plugin::RowAction;
use code_code_core::plugin::remote::{Connection, Opening};
use code_code_core::plugin::view::ItemAction;
use code_code_core::workspace::Command;
use code_code_tui_kit::theme;
use loft_protocol::ThreadId;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Position, Rect};
use ratatui::style::Style;

use super::{Flow, Wanted};
use crate::app::{Action, App};
use crate::chats::ChatOf;
use crate::panels::plugin_tree;
use crate::ui::{ListState, Painter, text};

/// What a menu is about.
#[derive(Clone, Debug)]
pub enum MenuOf {
    /// The app: its commands, under File, View, Build and Debug.
    Main,
    /// What F5 starts, and how.
    Run,
    /// Where a project is opened: on the machine named, else here.
    Open(Option<String>),
    /// The project at this index of the list.
    Project(usize),
    /// The machine added with this name.
    Machine(String),
    /// The thread of the chat of a project or a Lead.
    Thread(ChatOf, ThreadId),
    Document(DocumentId),
    /// A row of the explorer.
    Row(String),
    /// An item of the plugin's tree.
    Item(String),
    /// The changed files at these indices.
    Changes(Vec<usize>),
}

enum Item {
    Title(String),
    Separator,
    Choice { label: String, hint: String, checked: bool, action: Action },
    /// Opens a menu of its own beside it.
    Submenu(&'static str, Rc<dyn Fn() -> Vec<Item>>),
}

impl Item {
    fn choice(label: impl Into<String>, action: Action) -> Self {
        Item::Choice { label: label.into(), hint: String::new(), checked: false, action }
    }

    fn label(&self) -> &str {
        match self {
            Item::Title(label) | Item::Choice { label, .. } => label,
            Item::Submenu(label, _) => label,
            Item::Separator => "",
        }
    }

    /// What is drawn at the end of its row.
    fn hint(&self) -> &str {
        match self {
            Item::Choice { hint, .. } => hint,
            Item::Submenu(..) => "▸",
            Item::Title(_) | Item::Separator => "",
        }
    }

    fn can_be_chosen(&self) -> bool {
        matches!(self, Item::Choice { .. } | Item::Submenu(..))
    }
}

pub struct Menu {
    at: Position,
    items: Vec<Item>,
    list: ListState,
    /// The menu open beside the item selected. Its rows are numbered after this one's.
    submenu: Option<Box<Menu>>,
}

impl Menu {
    pub fn of(app: &mut App, of: &MenuOf, at: Position) -> Self {
        let items = match of {
            MenuOf::Main => main_items(app),
            MenuOf::Run => run_items(app),
            MenuOf::Open(machine) => open_items(&app.ide().read(), machine.as_deref()),
            MenuOf::Project(ix) => project_items(app, *ix),
            MenuOf::Machine(name) => machine_items(app, name),
            MenuOf::Thread(of, id) => vec![Item::choice("Rename", Action::RenameThread(of.clone(), id.clone()))],
            MenuOf::Document(id) => document_items(app, *id),
            MenuOf::Row(id) => row_items(app, id),
            MenuOf::Item(id) => tree_items(app, id),
            MenuOf::Changes(rows) => change_items(app, rows),
        };
        Self::with(items, at)
    }

    fn with(items: Vec<Item>, at: Position) -> Self {
        let mut menu = Self { at, items, list: ListState::default(), submenu: None };
        menu.move_by(0);
        menu
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// What choosing row `row` does; a submenu opens.
    pub fn choose(&mut self, row: usize) -> Option<Action> {
        if let Some(row) = row.checked_sub(self.items.len()) {
            return self.submenu.as_mut()?.choose(row);
        }
        match &self.items[row] {
            Item::Choice { action, .. } => Some(action.clone()),
            Item::Submenu(_, items) => {
                self.submenu = Some(Box::new(Self::with(items(), self.at)));
                self.list.select(row);
                None
            }
            Item::Title(_) | Item::Separator => None,
        }
    }

    /// Select the next choice `by` rows down (up when negative), or the first one there is.
    fn move_by(&mut self, by: isize) {
        let len = self.items.len();
        let step = match by {
            0 => 1,
            by => by,
        };
        let mut ix = self.list.selected as isize + by;
        while (0..len as isize).contains(&ix) {
            if self.items[ix as usize].can_be_chosen() {
                return self.list.select(ix as usize);
            }
            ix += step;
        }
    }

    pub fn scroll(&mut self, rows: isize) {
        match &mut self.submenu {
            Some(submenu) => submenu.scroll(rows),
            None => self.list.scroll(rows),
        }
    }

    pub fn key(&mut self, key: KeyEvent) -> Option<Action> {
        if let Some(submenu) = &mut self.submenu {
            return match submenu.key(key)? {
                Action::Choose(row) => Some(Action::Choose(self.items.len() + row)),
                Action::Dismiss => {
                    self.submenu = None;
                    None
                }
                action => Some(action),
            };
        }
        match key.code {
            KeyCode::Up => self.move_by(-1),
            KeyCode::Down => self.move_by(1),
            KeyCode::Enter => return Some(Action::Choose(self.list.selected)),
            KeyCode::Right if matches!(self.items.get(self.list.selected), Some(Item::Submenu(..))) => return Some(Action::Choose(self.list.selected)),
            KeyCode::Esc | KeyCode::Left => return Some(Action::Dismiss),
            _ => {}
        }
        None
    }

    pub fn draw(&mut self, painter: &mut Painter, window: Rect) {
        painter.hits.add(window, Action::Dismiss);
        self.draw_from(painter, window, 0);
    }

    /// Draw it, its first row numbered `first`, then the submenu open.
    fn draw_from(&mut self, painter: &mut Painter, window: Rect, first: usize) {
        let widest = self.items.iter().map(|item| text::width(item.label()) + text::width(item.hint()) + 2).max();
        let width = (widest.unwrap_or(0) as u16 + 6).min(window.width);
        let height = (self.items.len() as u16 + 2).min(window.height.saturating_sub(1));
        let x = self.at.x.min(window.right().saturating_sub(width));
        let y = self.at.y.min(window.bottom().saturating_sub(height));
        let area = Rect { x, y, width, height };
        painter.hits.add(area, Action::Nothing);
        painter.fill(area, theme::POPOVER);
        painter.frame(area, theme::BORDER);
        let shown = self.list.visible(self.items.len(), height.saturating_sub(2));
        for (ix, y) in shown.zip(area.y + 1..) {
            let line = Rect { x: area.x + 1, y, width: width.saturating_sub(2), height: 1 };
            let is_selected = self.list.selected == ix;
            if let Some(submenu) = self.submenu.as_mut().filter(|_| is_selected) {
                submenu.at = Position { x: area.right() - 1, y: y - 1 };
            }
            self.items[ix].draw(painter, line, is_selected, first + ix);
        }
        if let Some(submenu) = &mut self.submenu {
            submenu.draw_from(painter, window, first + self.items.len());
        }
    }
}

impl Item {
    /// Draw it in `line`, a click choosing row `row`.
    fn draw(&self, painter: &mut Painter, line: Rect, is_selected: bool, row: usize) {
        match self {
            Item::Title(title) => {
                painter.text(line.x + 1, line.y, line.width.saturating_sub(2), title, theme::MUTED);
                return;
            }
            Item::Separator => {
                painter.text(line.x, line.y, line.width, &"─".repeat(usize::from(line.width)), theme::BORDER);
                return;
            }
            Item::Choice { .. } | Item::Submenu(..) => {}
        }
        if is_selected {
            painter.select_row(line);
        } else if painter.is_hovered(line) {
            painter.tint(line, theme::ACTIVE);
        }
        if matches!(self, Item::Choice { checked: true, .. }) {
            painter.text(line.x + 1, line.y, 1, "✓", theme::ACCENT);
        }
        painter.text(line.x + 3, line.y, line.width.saturating_sub(4), self.label(), Style::new());
        painter.text_before(line.right().saturating_sub(1), line.y, self.hint(), theme::MUTED);
        painter.hits.add(line, Action::Choose(row));
    }
}

/// What the main menu says of the workspace shown.
struct MainMenu {
    /// What opens or adds something on this machine.
    openings: Vec<(String, Action)>,
    /// What the project is called (Close Solution).
    noun: String,
    explorer_title: String,
    has_terminals: bool,
    mcp_url: String,
}

/// The desktop's main menu, and what quits a terminal's app.
fn main_items(app: &mut App) -> Vec<Item> {
    let (openings, mcp_url) = {
        let ide = app.ide().read();
        (openings(&ide).chain(remotes(&ide)).collect(), code_code_mcp::local_url(ide.mcp_port()))
    };
    let state = app.view().map(|view| view.handle.read());
    let project = state.as_ref().and_then(|state| state.project_info());
    let menu = Rc::new(MainMenu {
        openings,
        noun: project.map_or_else(|| "Project".into(), |project| project.noun.clone()),
        explorer_title: project.map_or_else(|| "Explorer".into(), |project| project.explorer_title.clone()),
        has_terminals: state.as_ref().is_none_or(|state| state.has_terminals()),
        mcp_url,
    });
    let submenu = |label: &'static str, items: fn(&MainMenu) -> Vec<Item>| {
        let menu = menu.clone();
        Item::Submenu(label, Rc::new(move || items(&menu)))
    };
    vec![submenu("File", MainMenu::file), submenu("View", MainMenu::view), submenu("Build", MainMenu::build), submenu("Debug", MainMenu::debug), Item::Separator, command("Quit", "Quit")]
}

/// The command `name` of the command palette, called `label`.
fn command(label: impl Into<String>, name: &str) -> Item {
    let found = Action::commands().into_iter().find(|(other, _, _)| *other == name);
    let (_, hint, action) = found.expect("a menu lists commands of the palette");
    Item::Choice { label: label.into(), hint: hint.into(), checked: false, action }
}

impl MainMenu {
    fn file(&self) -> Vec<Item> {
        let openings = self.openings.iter().map(|(label, action)| Item::choice(label, action.clone()));
        let rest = [
            command("Open File...", "File: Open File..."),
            command("Go to File...", "Go to File..."),
            command("Find in Files...", "Search: Find in Files"),
            command("Next Search Result", "Search: Next Result"),
            command("Previous Search Result", "Search: Previous Result"),
            Item::Separator,
            command("Save", "File: Save"),
            command("Save All", "File: Save All"),
            Item::Separator,
            command(format!("Close {}", self.noun), "File: Close Project"),
            Item::Separator,
            Item::choice("Copy MCP Server URL", Action::Copy(self.mcp_url.clone())),
            command("Open Agent Instructions", "MCP: Open Agent Instructions"),
            command("Open Project Memory", "MCP: Open Project Memory"),
            command("Phone Notifications", "Phone: Open Notification Settings"),
        ];
        openings.chain(rest).collect()
    }

    fn view(&self) -> Vec<Item> {
        let mut items = Vec::new();
        if self.has_terminals {
            items.extend([command("Terminal", "Terminal: Toggle Panel"), command("New Terminal", "Terminal: New Terminal")]);
        }
        items.extend([
            command("Lead", "View: Toggle Lead"),
            command("Projects", "View: Toggle Projects"),
            command("Chat", "View: Toggle Chat"),
            command("Right Panel", "View: Toggle Right Panel"),
            command("Editor Area", "View: Toggle Editor Area"),
            command("Sync with Active Document", "View: Reveal Active File in Explorer"),
            Item::Separator,
            command(self.explorer_title.clone(), "View: Show Explorer"),
            command("Search", "Search: Find in Files"),
            command("Changes", "View: Show Changes"),
        ]);
        items
    }

    fn build(&self) -> Vec<Item> {
        vec![
            command(format!("Build {}", self.noun), "Build: Build All"),
            command(format!("Rebuild {}", self.noun), "Build: Rebuild All"),
            command("Build Startup Projects", "Build: Build Startup Projects"),
        ]
    }

    fn debug(&self) -> Vec<Item> {
        vec![
            command("Start / Continue", "Debug: Start Debugging"),
            command("Start Without Debugging", "Debug: Start Without Debugging"),
            command("Stop", "Debug: Stop"),
            command("Restart", "Debug: Restart"),
            Item::Separator,
            command("Break All", "Debug: Break All"),
            command("Step Over", "Debug: Step Over"),
            command("Step Into", "Debug: Step Into"),
            command("Step Out", "Debug: Step Out"),
            Item::Separator,
            command("Toggle Breakpoint", "Debug: Toggle Breakpoint"),
        ]
    }
}

/// The run menu of the project shown.
fn run_items(app: &mut App) -> Vec<Item> {
    let Some(menu) = app.view().and_then(|view| view.handle.read().run_menu()) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for section in &menu.sections {
        if !items.is_empty() {
            items.push(Item::Separator);
        }
        items.push(Item::Title(section.title.clone()));
        items.extend(section.choices().map(|choice| {
            let action = Action::send(Command::SelectRunOption { section: section.title.clone(), choice: choice.id.clone() });
            Item::Choice { label: choice.label.clone(), hint: String::new(), checked: choice.checked, action }
        }));
    }
    items
}

/// What opens a project file or a folder of this machine.
fn openings(ide: &Ide) -> impl Iterator<Item = (String, Action)> + use<> {
    let openings = ide.plugins().project_file_openings().into_iter().chain([Opening::Folder]);
    openings.map(|opening| (opening.label().to_string(), Action::AskForPath(Wanted::Opening(opening))))
}

/// What adds a machine.
fn remotes(ide: &Ide) -> impl Iterator<Item = (String, Action)> {
    ide.plugins().remotes().iter().enumerate().map(|(ix, plugin)| (plugin.add_label().to_string(), Action::AddMachine(ix)))
}

/// What opens a project on `machine`, this one for `None`, or makes one from a form there;
/// then, for this one, what adds a machine.
fn open_items(ide: &Ide, machine: Option<&str>) -> Vec<Item> {
    let mut items: Vec<Item> = match machine {
        Some(machine) => openings_on(ide, machine),
        None => openings(ide).map(|(label, action)| Item::choice(label, action)).collect(),
    };
    items.extend(ide.creation_forms(machine).into_iter().map(|(kind, form)| {
        let add = Action::AddProject { machine: machine.map(str::to_string), kind };
        Item::choice(format!("{}...", form.title), add)
    }));
    if machine.is_none() {
        items.push(Item::Separator);
        items.extend(remotes(ide).map(|(label, action)| Item::choice(label, action)));
    }
    items
}

/// What opens a project file or a folder of the machine added as `name`.
fn openings_on(ide: &Ide, name: &str) -> Vec<Item> {
    let Some(entry) = ide.machines().iter().find(|entry| entry.name() == name) else {
        return Vec::new();
    };
    let Some(plugin) = ide.plugins().remotes().by_kind(entry.plugin()).map(|plugin| plugin.kind()) else {
        return Vec::new();
    };
    let machine = entry.machine();
    let openings = machine.project_file_openings().into_iter().chain([Opening::Folder]);
    openings
        .map(|opening| {
            let (label, machine) = (opening.label().to_string(), machine.clone());
            Item::choice(label, Action::Do(Rc::new(move |app| Flow::start(app, plugin, machine.open_flow(opening.clone())))))
        })
        .collect()
}

/// The desktop's menu of the project at `ix`, and what moves it there by dragging.
fn project_items(app: &App, ix: usize) -> Vec<Item> {
    let ide = app.ide().read();
    let Some(project) = ide.projects().get(ix) else {
        return Vec::new();
    };
    let last = ide.projects().len() - 1;
    let mut items = Vec::new();
    if ide.is_editable(ix) {
        items.push(Item::choice("Edit...", Action::EditProject(ix)));
    }
    items.push(Item::choice("Remove Project", Action::CloseProject(project.reference())));
    items.extend(path_items(project.path()));
    items.push(Item::Separator);
    let moving = |to: usize| Action::Do(Rc::new(move |app: &mut App| app.ide().update(|ide| ide.move_project(ix, to))));
    if ix > 0 {
        items.push(Item::choice("Move Up", moving(ix - 1)));
    }
    if ix < last {
        items.push(Item::choice("Move Down", moving(ix + 1)));
    }
    items
}

/// What changes the machine added as `name`, and what disconnects from it while it is connected.
fn machine_items(app: &App, name: &str) -> Vec<Item> {
    let ide = app.ide().read();
    let Some(entry) = ide.machines().iter().find(|entry| entry.name() == name) else {
        return Vec::new();
    };
    let label = entry.label();
    let mut items = vec![Item::choice(format!("Edit {label}..."), Action::EditMachine(name.into()))];
    if entry.machine().connection() == Connection::Online {
        items.push(Item::choice(format!("Disconnect {label}"), Action::DisconnectMachine(name.into())));
    }
    if let Some(is_one) = entry.machine().is_test_machine() {
        items.push(Item::choice(test_machine_label(is_one), Action::SetTestMachine { machine: Some(name.into()), on: !is_one }));
    }
    items.push(Item::choice(format!("Remove {label}"), Action::RemoveMachine(name.into())));
    items
}

/// After a separator, what a menu offers for the file or folder at `path`.
fn path_items(path: &Path) -> [Item; 2] {
    [Item::Separator, Item::choice("Copy Full Path", Action::Copy(path.to_string_lossy().into_owned()))]
}

fn document_items(app: &mut App, id: DocumentId) -> Vec<Item> {
    let Some(view) = app.view() else {
        return Vec::new();
    };
    let state = view.handle.read();
    let Some(document) = state.document(id) else {
        return Vec::new();
    };
    let mut items = vec![Item::choice("Close", Action::CloseDocument(id)), Item::choice("Close All But This", Action::send(Command::CloseOthers { id }))];
    items.extend(path_items(&document.path));
    items
}

fn row_items(app: &mut App, id: &str) -> Vec<Item> {
    let Some(view) = app.view() else {
        return Vec::new();
    };
    let state = view.handle.read();
    let kind = explorer::kind_of(id);
    let actions = state.row_info(id).actions;
    let mut items: Vec<Item> = actions.into_iter().map(|RowAction { label, command }| Item::choice(label, Action::send(Command::RunRowCommand { command }))).collect();
    let path = explorer::path_of(id).filter(|_| matches!(kind, NodeKind::File | NodeKind::Folder));
    let folder = state.folder_at_row(id).filter(|_| matches!(kind, NodeKind::Root | NodeKind::Project | NodeKind::Folder));
    if !items.is_empty() && (path.is_some() || folder.is_some()) {
        items.push(Item::Separator);
    }
    if let Some(dir) = folder.clone() {
        items.push(Item::choice("Add File", Action::NewPath { dir: dir.clone(), folder: false }));
        items.push(Item::choice("Add Folder", Action::NewPath { dir, folder: true }));
        if view.explorer.copied.is_some() {
            items.push(Item::choice("Paste", Action::PasteAt(id.into())));
        }
    }
    let terminal = folder.map(|folder| Item::choice("Open in Terminal", Action::send(Command::OpenTerminalIn { folder })));
    let Some(path) = path else {
        if let Some(terminal) = terminal {
            items.extend([Item::Separator, terminal]);
        }
        return items;
    };
    if kind == NodeKind::File {
        items.push(Item::choice("Open", Action::OpenRow(id.into())));
        items.push(Item::Separator);
        items.push(Item::choice("Copy", Action::CopyFile(path.clone())));
    }
    if state.explorer().is_none_or(|root| root.id != id) {
        items.push(Item::choice("Rename", Action::RenamePath(path.clone())));
        items.push(Item::choice("Delete", Action::DeletePath(path.clone())));
    }
    items.extend(path_items(&path));
    items.extend(terminal);
    items
}

/// What the plugin does with item `id` of its tree.
fn tree_items(app: &mut App, id: &str) -> Vec<Item> {
    let Some(view) = app.view() else {
        return Vec::new();
    };
    let actions = view.handle.read().plugin_tree().map(|tree| plugin_tree::actions_of(tree, id)).unwrap_or_default();
    let run = |action: ItemAction| Item::choice(action.label, Action::send(Command::RunItemAction { item: id.into(), action: action.id }));
    actions.into_iter().map(run).collect()
}

fn change_items(app: &mut App, rows: &[usize]) -> Vec<Item> {
    let Some(view) = app.view() else {
        return Vec::new();
    };
    let changes = view.changes.at(rows);
    let mut items = Vec::new();
    if let [change] = changes.as_slice() {
        items.push(Item::choice("Open File", Action::send(Command::OpenFile { path: change.path.clone(), focus: true })));
        if change.kind != ChangeKind::Deleted {
            items.push(Item::choice("Reveal in Explorer", Action::RevealInExplorer(change.path.clone())));
        }
        items.extend(path_items(&change.path));
        items.push(Item::Separator);
    }
    if !changes.is_empty() {
        items.push(Item::choice("Revert", Action::Revert(changes)));
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::KeyModifiers;

    fn menu() -> MainMenu {
        MainMenu { openings: vec![("Open Folder...".into(), Action::Nothing)], noun: "Solution".into(), explorer_title: "Solution Explorer".into(), has_terminals: false, mcp_url: String::new() }
    }

    fn labels(items: &[Item]) -> Vec<&str> {
        items.iter().map(Item::label).filter(|label| !label.is_empty()).collect()
    }

    fn press(menu: &mut Menu, code: KeyCode) -> Option<Action> {
        menu.key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    #[test]
    fn the_main_menu_calls_the_project_as_its_plugin_does() {
        let menu = menu();
        assert_eq!(labels(&menu.file())[0], "Open Folder...");
        assert!(labels(&menu.file()).contains(&"Close Solution"));
        assert!(labels(&menu.view()).contains(&"Solution Explorer") && !labels(&menu.view()).contains(&"Terminal"));
        assert_eq!(labels(&menu.build()), ["Build Solution", "Rebuild Solution", "Build Startup Projects"]);
        assert_eq!(labels(&menu.debug()).len(), 9);
    }

    #[test]
    fn a_submenu_opens_beside_its_item_and_its_rows_come_after() {
        let items = vec![Item::choice("First", Action::Nothing), Item::Submenu("Build", Rc::new(|| menu().build()))];
        let mut menu = Menu::with(items, Position::default());
        press(&mut menu, KeyCode::Down);
        assert!(matches!(press(&mut menu, KeyCode::Right), Some(Action::Choose(1))));
        assert!(menu.choose(1).is_none());
        press(&mut menu, KeyCode::Down);
        assert!(matches!(press(&mut menu, KeyCode::Enter), Some(Action::Choose(3))));
        assert!(matches!(menu.choose(3), Some(Action::Send(_))));
        assert!(press(&mut menu, KeyCode::Left).is_none() && menu.submenu.is_none());
        assert!(matches!(press(&mut menu, KeyCode::Esc), Some(Action::Dismiss)));
    }
}
