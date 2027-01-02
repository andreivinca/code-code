//! What the editor area shows: the open documents, each as its content is.

mod diff;
mod editor;
mod find;
mod grid;
mod output;

use std::collections::HashMap;

use code_code_core::document::{self, PreviewKind};
use code_code_core::events::{DocumentId, TestRunId};
use code_code_core::handle::WorkspaceHandle;
use code_code_core::language_server::utf16_column;
use code_code_core::plugin::TestOutcome;
use code_code_core::workspace::{Command, Content, Document, FileView, Reply, TestReport, TextSource, WorkspaceState};
use code_code_tui_kit::markdown;
use code_code_tui_kit::theme;
use lsp_types::Position as LspPosition;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent};
use ratatui::layout::{Position, Rect};
use ratatui::style::Style;

use crate::app::Action;
use crate::overlays::Wanted;
use crate::ui::{ListState, Painter, text};
use diff::Diff;
use editor::{Editor, Marks};
use find::FindBar;
use grid::ViewState;
use output::Output;

/// What the app keeps of a document while its tab is open.
enum Shown {
    Editor(Box<Editor>),
    /// The diff, of the version of the document it was read from.
    Diff(Diff, u64),
    View(ViewState),
    Image,
    /// The details of a test, scrolled as a rendered text is.
    Test,
    TestOutput(Output),
}

struct Tab {
    shown: Shown,
    /// Where its rendered text (Markdown) is scrolled to.
    preview: ListState,
    /// The results of its last run.
    results: ViewState,
}

#[derive(Default)]
pub struct Documents {
    tabs: HashMap<DocumentId, Tab>,
    /// The bar that finds text, while it is open.
    pub find: Option<FindBar>,
    /// Where the results of the query shown were drawn last.
    results_area: Rect,
    /// Whether those have the keyboard, rather than the query.
    pub in_results: bool,
    /// Whether the last drawing left something to be done in another one.
    pub is_unfinished: bool,
}

impl Tab {
    fn of(document: &Document) -> Self {
        let shown = match document.content() {
            Content::Text { text, .. } => Shown::Editor(Box::new(Editor::new(document, text))),
            Content::Diff { patch, .. } => Shown::Diff(Diff::parse(patch.as_deref().unwrap_or_default(), &document.path), document.changes().version()),
            Content::View(_) => Shown::View(ViewState::default()),
            Content::Image => Shown::Image,
            Content::Test(_) => Shown::Test,
            Content::TestOutput(_) => Shown::TestOutput(Output::default()),
        };
        Self { shown, preview: ListState::default(), results: ViewState::default() }
    }

    fn reconcile(&mut self, document: &Document, own: Option<TextSource>) {
        match (&mut self.shown, document.content()) {
            (Shown::Editor(editor), Content::Text { .. }) => editor.reconcile(document, own),
            (Shown::Diff(diff, version), Content::Diff { patch, .. }) => {
                if *version != document.changes().version() {
                    let list = std::mem::take(&mut diff.list);
                    *diff = Diff::parse(patch.as_deref().unwrap_or_default(), &document.path);
                    (diff.list, *version) = (list, document.changes().version());
                }
            }
            (Shown::View(_), Content::View(_)) | (Shown::Image, Content::Image) | (Shown::Test, Content::Test(_)) | (Shown::TestOutput(_), Content::TestOutput(_)) => {}
            _ => *self = Self::of(document),
        }
    }
}

/// Whether the tab of `document` shows it rendered.
fn is_rendered(document: &Document) -> bool {
    document.file_view() == Some(FileView::Preview) && document::preview_kind(&document.path) == Some(PreviewKind::Markdown)
}

impl Documents {
    /// Follow the documents of `workspace`: those opened, closed and changed by others.
    pub fn reconcile(&mut self, workspace: &WorkspaceHandle) {
        let state = workspace.read();
        let own = workspace.frontend().map(TextSource::Frontend);
        self.tabs.retain(|id, _| state.document(*id).is_some());
        for document in state.docs().iter() {
            match self.tabs.get_mut(&document.id()) {
                Some(tab) => tab.reconcile(document, own),
                None => {
                    self.tabs.insert(document.id(), Tab::of(document));
                }
            }
        }
    }

    /// What asks `workspace` for what the tab with the output of the tests lacks, if one does:
    /// the tab, the run it is of and the command.
    pub fn ask_for_output(&mut self, workspace: &WorkspaceHandle) -> Option<(DocumentId, TestRunId, Command)> {
        let state = workspace.read();
        state.docs().iter().find_map(|document| {
            let output = document.test_output()?;
            match &mut self.tabs.get_mut(&document.id())?.shown {
                Shown::TestOutput(shown) => Some((document.id(), output.id, shown.ask(output)?)),
                _ => None,
            }
        })
    }

    /// Show `answer`, a part of the output of `run`, in the tab `id`; whether it was one.
    pub fn take_output(&mut self, id: DocumentId, run: TestRunId, answer: anyhow::Result<Reply>) -> bool {
        match self.tabs.get_mut(&id).map(|tab| &mut tab.shown) {
            Some(Shown::TestOutput(shown)) => shown.take(run, answer),
            _ => false,
        }
    }

    /// The editor of the document shown, when it shows its text.
    fn editor(&mut self, state: &dyn WorkspaceState) -> Option<&mut Editor> {
        let document = state.docs().active().filter(|document| !is_rendered(document))?;
        match &mut self.tabs.get_mut(&document.id())?.shown {
            Shown::Editor(editor) => Some(editor),
            _ => None,
        }
    }

    fn editor_shown(&self, state: &dyn WorkspaceState) -> Option<&Editor> {
        match &self.tabs.get(&state.docs().active()?.id())?.shown {
            Shown::Editor(editor) => Some(editor),
            _ => None,
        }
    }

    /// The text selected, when it is within a line.
    pub fn selected_text(&self, state: &dyn WorkspaceState) -> Option<String> {
        self.editor_shown(state)?.buffer.selected_text().filter(|selected| !selected.contains('\n'))
    }

    /// The one-based line and column of the caret.
    pub fn caret(&self, state: &dyn WorkspaceState) -> Option<(usize, usize)> {
        let caret = self.editor_shown(state)?.buffer.caret();
        Some((caret.line + 1, caret.column + 1))
    }

    /// Where the caret is as language servers count it.
    pub fn caret_for_server(&self, state: &dyn WorkspaceState) -> Option<LspPosition> {
        let buffer = &self.editor_shown(state)?.buffer;
        let caret = buffer.caret();
        Some(LspPosition::new(caret.line as u32, utf16_column(buffer.line(), text::byte_of(buffer.line(), caret.column))))
    }

    /// The line of the changed file that row `row` of the diff shown is.
    pub fn diff_line(&self, state: &dyn WorkspaceState, row: usize) -> Option<usize> {
        match &self.tabs.get(&state.docs().active()?.id())?.shown {
            Shown::Diff(diff, _) => diff.line_of(row),
            _ => None,
        }
    }

    /// What tells the engine of the user's edits and caret since the last time.
    pub fn news(&mut self, state: &dyn WorkspaceState) -> Vec<Command> {
        let document = state.docs().active();
        match (document, self.editor(state)) {
            (Some(document), Some(editor)) => editor.news(document),
            _ => Vec::new(),
        }
    }

    pub fn key(&mut self, key: KeyEvent, state: &dyn WorkspaceState) -> Option<Action> {
        let document = state.docs().active()?;
        if let Some(find) = self.find.as_mut().filter(|find| find.has_keyboard) {
            return find.key(key);
        }
        if key.code == KeyCode::Esc && self.find.is_some() {
            return Some(Action::CloseFind);
        }
        let tab = self.tabs.get_mut(&document.id())?;
        if key.code == KeyCode::F(6) && document.results().active().is_some() {
            self.in_results = !self.in_results;
            return None;
        }
        if self.in_results {
            match key.code {
                KeyCode::Esc => self.in_results = false,
                _ => tab.results.key(key),
            }
            return None;
        }
        if is_rendered(document) {
            return preview_key(&mut tab.preview, key);
        }
        match &mut tab.shown {
            Shown::Editor(editor) => return editor.key(key),
            Shown::Diff(diff, _) => return diff.key(key),
            Shown::View(view) => view.key(key),
            Shown::Test => return preview_key(&mut tab.preview, key),
            Shown::TestOutput(output) => output.key(key),
            Shown::Image => {}
        }
        None
    }

    /// What `key` does in a text the project's plugin runs (a query), where F5 runs it
    /// rather than the project.
    pub fn query_key(&self, key: KeyEvent, state: &dyn WorkspaceState) -> Option<Action> {
        let query = state.docs().active().filter(|document| document.is_scratch() && state.text_runner().is_some())?;
        match (key.modifiers, key.code) {
            (KeyModifiers::NONE, KeyCode::F(5)) | (KeyModifiers::CONTROL, KeyCode::Enter) => Some(run(query)),
            _ => None,
        }
    }

    pub fn paste(&mut self, text: &str, state: &dyn WorkspaceState) {
        if let Some(find) = self.find.as_mut().filter(|find| find.has_keyboard) {
            return find.field.insert(text);
        }
        if self.in_results {
            return;
        }
        if let Some(editor) = self.editor(state) {
            editor.buffer.insert(text);
            editor.show_caret();
        }
    }

    /// Scroll what is drawn at `at` by `rows`.
    pub fn scroll(&mut self, rows: isize, at: Position, state: &dyn WorkspaceState) {
        let Some(document) = state.docs().active() else {
            return;
        };
        let Some(tab) = self.tabs.get_mut(&document.id()) else {
            return;
        };
        match &mut tab.shown {
            _ if self.results_area.contains(at) => tab.results.list.scroll(rows),
            _ if is_rendered(document) => tab.preview.scroll(rows),
            Shown::Editor(editor) => editor.scroll(rows),
            Shown::Diff(diff, _) => diff.list.scroll(rows),
            Shown::View(view) => view.list.scroll(rows),
            Shown::Test => tab.preview.scroll(rows),
            Shown::TestOutput(output) => output.list.scroll(rows),
            Shown::Image => {}
        }
    }

    /// The text drawn in `area` was pressed; what a press beside a line does.
    pub fn press(&mut self, area: Rect, mouse: MouseEvent, count: u8, state: &dyn WorkspaceState) -> Option<Action> {
        if let Some(find) = &mut self.find {
            find.has_keyboard = false;
        }
        self.in_results = false;
        let path = state.docs().active()?.path.clone();
        let selecting = mouse.modifiers.contains(KeyModifiers::SHIFT);
        let row = self.editor(state)?.press(area, Position { x: mouse.column, y: mouse.row }, count, selecting)?;
        Some(Action::send(Command::ToggleBreakpoint { path, row }))
    }

    pub fn drag(&mut self, area: Rect, mouse: MouseEvent, state: &dyn WorkspaceState) {
        if let Some(editor) = self.editor(state) {
            editor.drag(area, Position { x: mouse.column, y: mouse.row });
        }
    }

    /// Open the bar that finds text, looking for what is selected.
    pub fn start_finding(&mut self, state: &dyn WorkspaceState) {
        let selected = self.selected_text(state);
        let known = self.find.take().map(|find| find.field.text().to_string());
        self.find = self.editor(state).is_some().then(|| FindBar::new(selected.or(known)));
    }

    /// Go to the next place of what the bar looks for, or the one before.
    pub fn step_find(&mut self, forward: bool, state: &dyn WorkspaceState) {
        let query = self.find.as_ref().map(|find| find.field.text().to_string());
        if let (Some(query), Some(editor)) = (query, self.editor(state)) {
            editor.find(&query, forward);
        }
    }

    pub fn draw(&mut self, painter: &mut Painter, area: Rect, has_keyboard: bool, state: &dyn WorkspaceState) {
        self.is_unfinished = false;
        self.results_area = Rect::default();
        let Some(document) = state.docs().active() else {
            return draw_empty(painter, area, state);
        };
        let Some(tab) = self.tabs.get_mut(&document.id()) else {
            return;
        };
        let mut body = area;
        let has_bar = document.file_view().is_some() || (document.is_scratch() && state.text_runner().is_some());
        if has_bar && body.height > 1 {
            draw_bar(painter, Rect { height: 1, ..body }, document, state);
            (body.y, body.height) = (body.y + 1, body.height - 1);
        }
        if let Some(result) = document.results().active().filter(|_| body.height > 8) {
            let height = body.height * 2 / 5;
            let results = Rect { y: body.bottom() - height, height, ..body };
            draw_result_tabs(painter, Rect { height: 1, ..results }, document);
            self.results_area = Rect { y: results.y + 1, height: height - 1, ..results };
            painter.hits.add(self.results_area, Action::GoToResults);
            tab.results.draw(painter, self.results_area, has_keyboard && self.in_results, &result.view);
            body.height -= height;
        }
        self.in_results &= !self.results_area.is_empty();
        if is_rendered(document) {
            return draw_preview(painter, body, document.text().unwrap_or_default(), &mut tab.preview);
        }
        match &mut tab.shown {
            Shown::Editor(editor) => {
                if let Some(find) = self.find.as_ref().filter(|_| body.height > 1) {
                    let row = Rect { height: 1, ..body };
                    draw_find(painter, row, find, editor, has_keyboard);
                    (body.y, body.height) = (body.y + 1, body.height - 1);
                }
                let statement = state.current_statement().filter(|(path, _)| document.is_file(path)).map(|(_, row)| row);
                let marks = Marks { breakpoints: state.breakpoints().rows(&document.path), statement, found: self.find.as_ref().map(|find| find.field.text()) };
                let typing = has_keyboard && !self.in_results && self.find.as_ref().is_none_or(|find| !find.has_keyboard);
                self.is_unfinished = !editor.draw(painter, body, typing, &marks);
            }
            Shown::Diff(diff, _) => diff.draw(painter, body, has_keyboard),
            Shown::View(shown) => {
                if let Some(view) = document.view() {
                    shown.draw(painter, body, has_keyboard, view);
                }
            }
            Shown::Test => {
                if let Some(test) = document.test() {
                    draw_preview(painter, body, &test_details(test), &mut tab.preview);
                }
            }
            Shown::TestOutput(shown) => {
                if let Some(output) = document.test_output() {
                    shown.draw(painter, body, &output.command);
                }
            }
            Shown::Image => {
                painter.text(body.x + 2, body.y + 1, body.width.saturating_sub(4), "An image, which a terminal cannot show.", theme::MUTED);
            }
        }
    }
}

/// The details of a test as Markdown: how it ended, where it failed and what it printed, or that
/// it did not run.
fn test_details(test: &TestReport) -> String {
    let Some(ending) = &test.ending else {
        return format!("**{}**\n\n{} · not run yet\n", test.test.name, test.test.group);
    };
    let outcome = match ending.outcome {
        TestOutcome::Passed => "passed",
        TestOutcome::Failed => "failed",
        TestOutcome::Ignored => "ignored",
    };
    let place = ending.place.as_ref().map(|place| format!(" · {}:{}", place.path.display(), place.line)).unwrap_or_default();
    let mut text = format!("**{}**\n\n{} · {outcome}{place}\n", test.test.name, test.test.group);
    if !ending.details.is_empty() {
        text.push_str(&format!("\n```\n{}\n```\n", ending.details));
    }
    text
}

/// What runs the text of `document`: what is selected of it, or all.
fn run(document: &Document) -> Action {
    Action::send(Command::RunDocument { id: document.id(), only: document.selected_text() })
}

fn preview_key(list: &mut ListState, key: KeyEvent) -> Option<Action> {
    match key.code {
        KeyCode::Up => list.scroll(-1),
        KeyCode::Down => list.scroll(1),
        KeyCode::PageUp => list.scroll(-20),
        KeyCode::PageDown | KeyCode::Char(' ') => list.scroll(20),
        KeyCode::Home => list.select(0),
        KeyCode::End => list.scroll(isize::MAX),
        _ => {}
    }
    None
}

fn draw_find(painter: &mut Painter, row: Rect, find: &FindBar, editor: &Editor, has_keyboard: bool) {
    let places: Vec<_> = editor.places_of(find.field.text()).collect();
    let at = editor.buffer.selection().and_then(|selected| places.iter().position(|place| *place == selected));
    find.draw(painter, row, at, places.len(), has_keyboard);
}

/// Draw the switch between source and rendered, and what runs a query, in the row `area`.
fn draw_bar(painter: &mut Painter, area: Rect, document: &Document, state: &dyn WorkspaceState) {
    painter.fill(area, theme::POPOVER);
    let id = document.id();
    let mut x = area.x + 1;
    for (label, view) in [(" Source ", FileView::Source), (" Preview ", FileView::Preview)] {
        let Some(current) = document.file_view() else {
            break;
        };
        let style = match current == view {
            true => Style::new().fg(theme::BRIGHT).bg(theme::ACTIVE),
            false => Style::new().fg(theme::MUTED),
        };
        x += painter.button(x, area.y, label, style, Action::send(Command::SetFileView { id, view }));
    }
    if let Some(runner) = state.text_runner().filter(|_| document.is_scratch()) {
        match state.running().is_some() {
            true => x += painter.button(x, area.y, " ■ Cancel ", theme::ERROR, Action::send(Command::CancelRun)),
            false => x += painter.button(x, area.y, " ▷ Execute ", theme::RUNNING, run(document)),
        }
        let context = format!(" {}: {} ▾ ", runner.context_label, document.context().unwrap_or("default"));
        x += 1 + painter.button(x + 1, area.y, &context, theme::MUTED, Action::ChooseContext(id));
        if let Some(running) = state.running() {
            painter.text(x + 1, area.y, area.right().saturating_sub(x + 1), &format!("Running {}...", running.what), theme::MUTED);
        }
    }
}

fn draw_result_tabs(painter: &mut Painter, area: Rect, document: &Document) {
    painter.fill(area, theme::POPOVER);
    let id = document.id();
    let mut x = area.x + 1;
    for (ix, result) in document.results().iter().enumerate() {
        let style = match document.results().active_index() == Some(ix) {
            true => Style::new().fg(theme::BRIGHT).bg(theme::ACTIVE),
            false => Style::new().fg(theme::MUTED),
        };
        x += painter.button(x, area.y, &format!(" {} ", result.view.title), style, Action::send(Command::SelectResult { id, ix }));
    }
    painter.button_before(area.right(), area.y, " × ", theme::MUTED, Action::send(Command::CloseResults { id }));
}

fn draw_preview(painter: &mut Painter, area: Rect, source: &str, list: &mut ListState) {
    let lines = markdown::render(source, usize::from(area.width.saturating_sub(5)), Style::new().fg(theme::FOREGROUND));
    let shown = list.visible(lines.len(), area.height);
    painter.scrollbar(area, shown.start, lines.len());
    for (row, line) in lines[shown].iter().enumerate() {
        painter.line(Rect { x: area.x + 2, y: area.y + row as u16, width: area.width.saturating_sub(4), height: 1 }, line);
    }
}

/// What the editor area shows without a document: the keys to begin with.
fn draw_empty(painter: &mut Painter, area: Rect, state: &dyn WorkspaceState) {
    let hints: &[(&str, &str, Action)] = &[
        ("Go to file", "Ctrl+P", Action::GoToFile),
        ("Find in files", "Ctrl+Shift+F", Action::FindInFiles),
        ("Open a project", "Ctrl+O", Action::AskForPath(Wanted::Project)),
        ("Every command", "Alt+X", Action::ShowCommands),
        ("Move between panels", "Alt+arrows", Action::Nothing),
        ("Click by a label", "Alt+G", Action::ShowLabels),
    ];
    let shown = match state.project_info() {
        Some(_) => hints,
        None => &hints[2..],
    };
    let width = 36.min(area.width);
    let (x, top) = (area.x + (area.width - width) / 2, area.y + area.height.saturating_sub(shown.len() as u16) / 2);
    for (row, (label, keys, action)) in shown.iter().enumerate() {
        let line = Rect { x, y: top + row as u16, width, height: 1 };
        if line.y >= area.bottom() {
            return;
        }
        let color = match painter.is_hovered(line) {
            true => theme::BRIGHT,
            false => theme::MUTED,
        };
        painter.text(line.x, line.y, width, label, color);
        painter.text_before(line.right(), line.y, keys, theme::FAINT);
        painter.hits.add(line, action.clone());
    }
}
