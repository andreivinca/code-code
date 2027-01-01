//! The palette: a box to type in over the rows that match, as VS Code's.

use std::collections::HashSet;
use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use code_code_core::explorer::{self, FolderEntry};
use code_code_core::fuzzy::fuzzy_match;
use code_code_core::paths;
use code_code_core::plugin::remote::{FlowAnswer, Opening, Pick};
use code_code_core::runtime::Model;
use code_code_core::workspace::{CodePlace, Command, WorkspaceState, create_folder};
use code_code_core::{Ide, plugin};
use code_code_tui_kit::theme;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use super::{Flow, Prompt};
use crate::app::{Action, App};
use crate::ui::{ListState, Painter, TextField, text};

const MAX_WIDTH: u16 = 90;
/// The most rows that show at once.
const MAX_HEIGHT: u16 = 16;
/// Rows found at most; more would only slow typing down.
const MAX_ROWS: usize = 200;

/// Where the rows come from.
enum Source {
    Commands(Vec<Entry>),
    Files(Files),
    /// The folders of the path typed, and what is wanted in it.
    Paths(Model<Ide>, Wanted),
    /// Places of a symbol: whatever the user is to choose among.
    Choices(Vec<Entry>),
    /// A step of a remote plugin's flow.
    Pick(Flow, Pick),
    /// A flow works on its next step; the number tells it from the others.
    Working(u64),
}

/// What the path typed is to be of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wanted {
    /// A project of any kind: its file or its folder.
    Project,
    /// What this menu entry of the plugins opens.
    Opening(Opening),
    /// Any file, to edit.
    File,
}

impl Wanted {
    fn title(&self) -> &str {
        match self {
            Wanted::Project => "Open Project",
            Wanted::Opening(opening) => opening.label().trim_end_matches("..."),
            Wanted::File => "Open File",
        }
    }

    fn placeholder(&self) -> &'static str {
        match self {
            Wanted::Project => "The path of a folder or project file",
            Wanted::Opening(opening) if opening.is_folder() => "The path of a folder",
            Wanted::Opening(_) => "The path of a project file",
            Wanted::File => "The path of a file",
        }
    }

    fn takes_folder(&self) -> bool {
        match self {
            Wanted::Project => true,
            Wanted::Opening(opening) => opening.is_folder(),
            Wanted::File => false,
        }
    }

    /// Whether it is a file the plugins open as projects of `kind`.
    fn takes_file(&self, kind: &str) -> bool {
        match self {
            Wanted::Project => kind != plugin::FOLDER_KIND,
            Wanted::Opening(Opening::ProjectFile { kind: wanted, .. }) => kind == wanted,
            Wanted::Opening(Opening::Folder | Opening::ChooseFolder) => false,
            Wanted::File => true,
        }
    }

    /// What opens `path`.
    fn open(&self, path: PathBuf) -> Action {
        match self {
            Wanted::Project | Wanted::Opening(_) => Action::OpenProject(path),
            Wanted::File => Action::send(Command::OpenFile { path, focus: true }),
        }
    }
}

struct Entry {
    label: String,
    detail: String,
    action: Action,
}

struct Files {
    candidates: Vec<File>,
    /// The open documents' files, listed first while nothing is typed.
    recent: Vec<PathBuf>,
}

struct File {
    path: PathBuf,
    name: String,
    /// Its folder relative to the project, with `/` separators.
    dir: String,
}

struct Row {
    label: String,
    detail: String,
    /// The characters of the label the query matched.
    matched: HashSet<usize>,
    action: Action,
}

impl Row {
    fn plain(label: impl Into<String>, detail: impl Into<String>, action: Action) -> Self {
        Self { label: label.into(), detail: detail.into(), matched: HashSet::new(), action }
    }
}

pub struct Palette {
    title: Option<String>,
    field: TextField,
    source: Source,
    rows: Vec<Row>,
    pub list: ListState,
    /// What is done when the user closes it without choosing.
    pub given_up: Option<Action>,
}

impl Palette {
    fn new(source: Source, title: Option<String>, placeholder: &str, query: &str) -> Self {
        let mut field = TextField::new(placeholder);
        field.set(query);
        let mut palette = Self { title, field, source, rows: Vec::new(), list: ListState::default(), given_up: None };
        palette.find();
        palette
    }

    /// The app's commands, then those of `others`.
    pub fn commands(others: Vec<(String, Action)>) -> Self {
        let own = Action::commands().into_iter().map(|(label, key, action)| Entry { label: label.into(), detail: key.into(), action });
        let others = others.into_iter().map(|(label, action)| Entry { label, detail: String::new(), action });
        Self::new(Source::Commands(own.chain(others).collect()), None, "Search commands", "")
    }

    /// The files of the project of `state`; `None` when it has none open.
    pub fn files(state: &dyn WorkspaceState) -> Option<Self> {
        let base = state.project_info()?.dir.clone();
        let mut found = Vec::new();
        if let Some(root) = state.explorer() {
            explorer::collect_files(root, &mut found);
        }
        found.sort();
        found.dedup();
        let candidates = found.into_iter().map(|path| File { name: paths::file_name(&path), dir: paths::relative_dir(&path, &base), path }).collect();
        // The active document last: the file wanted is another one.
        let mut recent: Vec<PathBuf> = state.docs().iter().map(|document| document.path.clone()).collect();
        if let Some(active) = state.docs().active_index() {
            let path = recent.remove(active);
            recent.push(path);
        }
        Some(Self::new(Source::Files(Files { candidates, recent }), None, "Search files by name", ""))
    }

    /// The folders of this machine from the home folder, to open what is `wanted`.
    pub fn paths(ide: &Model<Ide>, wanted: Wanted) -> Self {
        let home = std::env::home_dir().unwrap_or_default();
        Self::paths_from(ide, wanted, &home)
    }

    fn paths_from(ide: &Model<Ide>, wanted: Wanted, folder: &Path) -> Self {
        let path = format!("{}{MAIN_SEPARATOR}", folder.display().to_string().trim_end_matches(MAIN_SEPARATOR));
        let (title, placeholder) = (wanted.title().to_string(), wanted.placeholder());
        Self::new(Source::Paths(ide.clone(), wanted), Some(title), placeholder, &path)
    }

    /// Places of a symbol, to go to one.
    pub fn places(places: &[CodePlace]) -> Self {
        let entry = |place: &CodePlace| Entry {
            label: format!("{}:{}  {}", paths::file_name(&place.path), place.line, place.text.trim()),
            detail: place.path.parent().map(|dir| dir.display().to_string()).unwrap_or_default(),
            action: Action::send(Command::OpenAt { path: place.path.clone(), line: place.line as usize, column: place.column as usize }),
        };
        Self::new(Source::Choices(places.iter().map(entry).collect()), None, "Search the places found", "")
    }

    /// Choices of a label, what to know of it and what it does, under `title`.
    pub fn choices(title: &str, choices: Vec<(String, String, Action)>) -> Self {
        let entries = choices.into_iter().map(|(label, detail, action)| Entry { label, detail, action }).collect();
        Self::new(Source::Choices(entries), Some(title.into()), "Search", "")
    }

    /// It, doing `action` when the user closes it without choosing.
    pub fn or_else(self, action: Action) -> Self {
        Self { given_up: Some(action), ..self }
    }

    /// The step `pick` of `flow`.
    pub fn pick(flow: Flow, pick: Pick) -> Self {
        let (title, placeholder, query) = (pick.title.clone(), pick.placeholder.clone(), pick.query.clone());
        Self::new(Source::Pick(flow, pick), title, &placeholder, &query)
    }

    /// One that says `working` until what it waits for replaces it, and the number that
    /// tells it from others.
    pub fn working(working: &str) -> (Self, u64) {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        (Self::new(Source::Working(serial), None, working, ""), serial)
    }

    pub fn waits_as(&self, serial: u64) -> bool {
        matches!(self.source, Source::Working(waiting) if waiting == serial)
    }

    pub fn action(&self, row: usize) -> Option<Action> {
        self.rows.get(row).map(|row| row.action.clone())
    }

    /// Find the rows for what is typed.
    fn find(&mut self) {
        let query = self.field.text();
        self.rows = match &self.source {
            Source::Commands(entries) | Source::Choices(entries) => matching(entries, query),
            Source::Files(files) => files.matching(query),
            Source::Paths(ide, wanted) => path_rows(ide, wanted, query),
            Source::Pick(flow, pick) => pick_rows(flow, pick, query),
            Source::Working(_) => Vec::new(),
        };
        self.list = ListState::default();
    }

    pub fn paste(&mut self, text: &str) {
        self.field.insert(text);
        self.find();
    }

    pub fn key(&mut self, key: KeyEvent) -> Option<Action> {
        let len = self.rows.len();
        match key.code {
            KeyCode::Esc => return Some(Action::Dismiss),
            KeyCode::Char('c') if key.modifiers == KeyModifiers::CONTROL => return Some(Action::Dismiss),
            KeyCode::Enter | KeyCode::Tab => return Some(Action::Choose(self.list.selected)),
            KeyCode::Up => self.list.move_by(-1, len),
            KeyCode::Down => self.list.move_by(1, len),
            KeyCode::PageUp => self.list.move_by(-(MAX_HEIGHT as isize), len),
            KeyCode::PageDown => self.list.move_by(MAX_HEIGHT as isize, len),
            _ => {
                let typed = self.field.text().to_string();
                self.field.key(key);
                if self.field.text() != typed {
                    self.find();
                }
            }
        }
        None
    }

    /// What it says when no row matches.
    fn empty_text(&self) -> &'static str {
        match &self.source {
            Source::Working(_) => "Working...",
            Source::Pick(_, pick) if pick.items.is_empty() => "Type it, then press Enter",
            _ => "Nothing matches",
        }
    }

    pub fn draw(&mut self, painter: &mut Painter, window: Rect) {
        let width = MAX_WIDTH.min(window.width);
        let titled = u16::from(self.title.is_some());
        let rows = (self.rows.len().max(1) as u16).min(MAX_HEIGHT).min(window.height.saturating_sub(5 + titled));
        let area = Rect { x: window.x + (window.width - width) / 2, y: window.y + 1, width, height: rows + 3 + titled }.intersection(window);
        painter.hits.add(window, Action::Dismiss);
        painter.hits.add(area, Action::Nothing);
        painter.fill(area, theme::POPOVER);
        painter.frame(area, theme::BORDER);
        let inside = Rect { x: area.x + 1, y: area.y + 1, width: width.saturating_sub(2), height: area.height.saturating_sub(2) };
        if let Some(title) = &self.title {
            painter.text(inside.x + 1, inside.y, inside.width - 2, title, theme::MUTED);
        }
        self.field.draw(painter, Rect { y: inside.y + titled, height: 1, ..inside }, true);
        let top = inside.y + titled + 1;
        if self.rows.is_empty() {
            painter.text(inside.x + 1, top, inside.width - 2, self.empty_text(), theme::MUTED);
        }
        let shown = self.list.visible(self.rows.len(), rows);
        painter.scrollbar(Rect { y: top, height: rows, ..inside }, shown.start, self.rows.len());
        for (line, ix) in shown.enumerate() {
            let line = Rect { y: top + line as u16, width: inside.width - 1, height: 1, ..inside };
            draw_row(painter, line, &self.rows[ix], self.list.selected == ix);
            painter.hits.add(line, Action::Choose(ix));
        }
    }
}

/// Draw `row`, the characters its query matched brighter.
fn draw_row(painter: &mut Painter, line: Rect, row: &Row, selected: bool) {
    if selected {
        painter.select_row(line);
    } else if painter.is_hovered(line) {
        painter.tint(line, theme::ACTIVE);
    }
    let x = line.x + 1;
    let columns = usize::from((line.right() - 1).saturating_sub(x));
    let label = text::fit(&row.label, columns);
    let mut at = 0;
    for (ix, c) in label.chars().enumerate() {
        let style = match row.matched.contains(&ix) {
            true => Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD),
            false => Style::new().fg(theme::FOREGROUND),
        };
        at = painter.cells_from(Rect { x, width: columns as u16, ..line }, 0, at, c.encode_utf8(&mut [0; 4]), style);
    }
    let left = columns.saturating_sub(at + 2);
    if left > 3 {
        painter.text_before(line.right() - 1, line.y, &text::fit(&row.detail, left), theme::MUTED);
    }
}

/// The `entries` whose label has what is typed, the best first.
fn matching(entries: &[Entry], query: &str) -> Vec<Row> {
    let row = |entry: &Entry, positions: Vec<usize>| Row { matched: positions.into_iter().collect(), ..Row::plain(&entry.label, &entry.detail, entry.action.clone()) };
    let query: String = query.split_whitespace().collect();
    if query.is_empty() {
        return entries.iter().map(|entry| row(entry, Vec::new())).collect();
    }
    let mut found: Vec<(i64, Row)> = entries.iter().filter_map(|entry| fuzzy_match(&query, "", &entry.label).map(|(score, positions)| (score, row(entry, positions)))).collect();
    found.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    found.into_iter().map(|(_, row)| row).collect()
}

impl Files {
    /// The files whose path has what is typed, the best first; the open ones first while
    /// nothing is.
    fn matching(&self, query: &str) -> Vec<Row> {
        let query = query.split_whitespace().collect::<String>().replace('\\', "/");
        if query.is_empty() {
            let recent = self.recent.iter().filter_map(|path| self.candidates.iter().find(|file| file.path == *path));
            let rest = self.candidates.iter().filter(|file| !self.recent.contains(&file.path));
            return recent.chain(rest).take(MAX_ROWS).map(|file| file.row(&[])).collect();
        }
        let mut found: Vec<_> = self.candidates.iter().filter_map(|file| fuzzy_match(&query, &file.dir, &file.name).map(|(score, positions)| (score, positions, file))).collect();
        found.sort_by(|(left, _, a), (right, _, b)| right.cmp(left).then(a.dir.len().cmp(&b.dir.len())).then(a.name.cmp(&b.name)));
        found.into_iter().take(MAX_ROWS).map(|(_, positions, file)| file.row(&positions)).collect()
    }
}

impl File {
    /// Its row, `positions` being the characters matched in its folder, `/` and its name.
    fn row(&self, positions: &[usize]) -> Row {
        let before_name = match self.dir.is_empty() {
            true => 0,
            false => self.dir.chars().count() + 1,
        };
        let matched = positions.iter().filter_map(|position| position.checked_sub(before_name)).collect();
        Row { matched, ..Row::plain(&self.name, &self.dir, Action::send(Command::OpenFile { path: self.path.clone(), focus: true })) }
    }
}

/// The path typed itself, when it is one `wanted`, a new folder in it, when a folder is wanted
/// and nothing is typed after its separator, then the folders and files wanted of its folder
/// whose names start as it ends.
fn path_rows(ide: &Model<Ide>, wanted: &Wanted, query: &str) -> Vec<Row> {
    let typed = paths_expanded(query);
    let (folder, start) = match query.ends_with(['/', MAIN_SEPARATOR]) {
        true => (typed.clone(), String::new()),
        false => (typed.parent().map(Path::to_path_buf).unwrap_or_default(), paths::file_name(&typed).to_lowercase()),
    };
    let mut rows = Vec::new();
    let is_wanted = match typed.is_dir() {
        true => wanted.takes_folder(),
        false => typed.exists() && wanted.takes_file(kind_of(ide, &typed)),
    };
    if is_wanted {
        rows.push(Row::plain(format!("Open {}", typed.display()), kind_name(kind_of(ide, &typed)), wanted.open(typed.clone())));
    }
    if start.is_empty() && typed.is_dir() && wanted.takes_folder() {
        let (ide, wanted) = (ide.clone(), wanted.clone());
        rows.push(Row::plain("New folder...", "", Action::Do(Rc::new(move |app| ask_for_new_folder(app, &ide, &wanted, &typed)))));
    }
    let mut entries: Vec<FolderEntry> = explorer::directory_entries(&folder).filter(|entry| entry.name.to_lowercase().starts_with(&start) && (!entry.name.starts_with('.') || start.starts_with('.'))).collect();
    entries.sort_by_key(|entry| (!entry.is_dir, entry.name.to_lowercase()));
    for entry in entries {
        let path = folder.join(&entry.name);
        let kind = kind_of(ide, &path);
        if entry.is_dir {
            let (ide, wanted) = (ide.clone(), wanted.clone());
            let go_on = Action::Do(Rc::new(move |app| app.open_palette(Palette::paths_from(&ide, wanted.clone(), &path))));
            rows.push(Row::plain(format!("{}{MAIN_SEPARATOR}", entry.name), kind_name(kind), go_on));
        } else if wanted.takes_file(kind) {
            rows.push(Row::plain(&entry.name, kind_name(kind), wanted.open(path)));
        }
    }
    rows
}

/// Ask for the name of a new folder in `parent`, then go on from it to what is `wanted`.
fn ask_for_new_folder(app: &mut App, ide: &Model<Ide>, wanted: &Wanted, parent: &Path) {
    let (ide, wanted, parent) = (ide.clone(), wanted.clone(), parent.to_path_buf());
    app.ask(Prompt::text(format!("Name of the new folder in {}", parent.display()), "", move |app, name| match create_folder(&parent, &name) {
        Ok(created) => app.open_palette(Palette::paths_from(&ide, wanted, &created)),
        Err(error) => app.tell("Could not create the folder", format!("{error:#}")),
    }));
}

/// The kind of project the plugins open `path` as.
fn kind_of(ide: &Model<Ide>, path: &Path) -> &'static str {
    ide.read().plugins().kind_of(path)
}

/// What a row says of a path that opens as a project of `kind`: nothing of a plain folder or
/// file.
fn kind_name(kind: &'static str) -> &'static str {
    match kind {
        plugin::FOLDER_KIND => "",
        kind => kind,
    }
}

/// The path `typed`, with `~` for the home folder.
fn paths_expanded(typed: &str) -> PathBuf {
    match (typed.strip_prefix('~'), std::env::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest.trim_start_matches(['/', MAIN_SEPARATOR])),
        _ => PathBuf::from(typed),
    }
}

/// The rows of `pick` whose label has what is typed after the pick's own query, then what
/// is typed itself, when the pick takes it.
fn pick_rows(flow: &Flow, pick: &Pick, query: &str) -> Vec<Row> {
    let answering = |answer: FlowAnswer| {
        let (flow, working) = (flow.clone(), pick.working.clone());
        Action::Do(Rc::new(move |app| flow.answer(app, answer.clone(), &working)))
    };
    let narrowed = query.strip_prefix(pick.query.as_str()).map(str::to_lowercase);
    let matches = |label: &str| narrowed.as_ref().is_some_and(|narrowed| label.to_lowercase().contains(narrowed));
    let items = pick.items.iter().enumerate().filter(|(_, item)| matches(&item.label));
    let mut rows: Vec<Row> = items.map(|(ix, item)| Row::plain(&item.label, &item.detail, answering(FlowAnswer::Item(ix)))).collect();
    if let Some(typed) = pick.typed.as_ref().filter(|_| query != pick.query && !query.is_empty()) {
        rows.push(Row::plain(typed.replace("{}", query), "", answering(FlowAnswer::Typed(query.to_string()))));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|row| row.label.as_str()).collect()
    }

    #[test]
    fn files_are_found_by_folder_and_name_and_open_ones_come_first() {
        let file = |dir: &str, name: &str| File { path: PathBuf::from(dir).join(name), name: name.into(), dir: dir.into() };
        let files = Files { candidates: vec![file("src", "app.rs"), file("src/ui", "list.rs")], recent: vec![PathBuf::from("src/ui/list.rs")] };
        assert_eq!(labels(&files.matching("")), ["list.rs", "app.rs"]);
        let found = files.matching("ui/li");
        assert_eq!((labels(&found), found[0].matched.contains(&0)), (vec!["list.rs"], true));
        assert!(files.matching("nothing").is_empty());
    }

    #[test]
    fn each_entry_that_opens_a_path_takes_what_it_is_for() {
        let solution = Wanted::Opening(Opening::ProjectFile { kind: "dotnet".into(), label: "Open .net Solution...".into() });
        assert_eq!((solution.title(), solution.takes_folder()), ("Open .net Solution", false));
        assert!(solution.takes_file("dotnet") && !solution.takes_file("rust"));
        let folder = Wanted::Opening(Opening::Folder);
        assert!(folder.takes_folder() && !folder.takes_file("dotnet"));
        assert!(Wanted::Project.takes_file("rust") && !Wanted::Project.takes_file(plugin::FOLDER_KIND));
        assert!(Wanted::File.takes_file(plugin::FOLDER_KIND) && !Wanted::File.takes_folder());
    }

    #[test]
    fn a_new_folder_is_offered_in_the_folder_shown_when_a_folder_is_wanted() {
        let ide = Ide::in_memory(plugin::Plugins::new(Vec::new(), Vec::new()));
        let folder = std::env::temp_dir();
        let offers = |wanted: Wanted, typed: &str| {
            let query = format!("{}{MAIN_SEPARATOR}{typed}", folder.display());
            labels(&path_rows(&ide, &wanted, &query)).contains(&"New folder...")
        };
        assert!(offers(Wanted::Opening(Opening::Folder), "") && offers(Wanted::Project, ""));
        assert!(!offers(Wanted::Opening(Opening::Folder), "no-such-folder"));
        assert!(!offers(Wanted::File, ""));
    }

    #[test]
    fn a_command_is_found_by_a_part_of_its_name() {
        let mut palette = Palette::commands(Vec::new());
        palette.paste("toggle chat");
        assert_eq!(labels(&palette.rows)[0], "View: Toggle Chat");
    }
}
