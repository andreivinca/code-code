//! Back and Forward through editor locations, shared by keyboard and MCP navigation.

use std::path::{Path, PathBuf};

use gpui_kit::component::input::{Position, RopeExt};
use gpui_kit::*;
use serde_json::{Value, json};

use super::Workspace;
use crate::paths;

const HISTORY_LIMIT: usize = 200;

#[derive(Clone, Debug)]
pub(super) struct Location {
    path: PathBuf,
    position: Position,
}

impl PartialEq for Location {
    fn eq(&self, other: &Self) -> bool {
        paths::same_path(&self.path, &other.path) && self.position == other.position
    }
}

#[derive(Default)]
pub(super) struct NavigationHistory {
    back: Vec<Location>,
    forward: Vec<Location>,
    /// Set while the editor moves to a location, so the move itself is not recorded.
    suspended: bool,
}

impl NavigationHistory {
    fn push(stack: &mut Vec<Location>, location: Location) {
        if stack.last() == Some(&location) {
            return;
        }
        stack.push(location);
        if stack.len() > HISTORY_LIMIT {
            stack.remove(0);
        }
    }

    fn record(&mut self, location: Location) {
        if self.suspended {
            return;
        }
        Self::push(&mut self.back, location);
        self.forward.clear();
    }

    fn take(&mut self, backward: bool, current: Option<Location>) -> Option<Location> {
        let (source, destination) = if backward { (&mut self.back, &mut self.forward) } else { (&mut self.forward, &mut self.back) };
        while let Some(location) = source.pop() {
            if current.as_ref() == Some(&location) {
                continue;
            }
            if let Some(current) = current {
                Self::push(destination, current);
            }
            return Some(location);
        }
        None
    }

    pub(super) fn rename(&mut self, from: &Path, to: &Path) {
        for location in self.back.iter_mut().chain(&mut self.forward) {
            if let Some(path) = paths::moved(&location.path, from, to) {
                location.path = path;
            }
        }
    }
}

impl Workspace {
    fn current_location(&self, cx: &App) -> Option<Location> {
        let doc = self.docs.active()?;
        Some(Location { path: doc.path.clone(), position: doc.editor()?.read(cx).cursor_position() })
    }

    pub(super) fn remember_location(&mut self, cx: &App) {
        if let Some(location) = self.current_location(cx) {
            self.navigation.record(location);
        }
    }

    /// Open a character or UTF-16 position as one jump, without recording an intermediate tab location.
    pub(super) fn open_position(&mut self, path: &Path, position: Position, utf16: bool, window: &mut Window, cx: &mut Context<Self>) {
        let previous = self.current_location(cx);
        self.move_to(path, position, utf16, window, cx);
        if self.current_location(cx) != previous {
            if let Some(previous) = previous {
                self.navigation.record(previous);
            }
        }
    }

    /// Put the caret at `position` in `path`, recording nothing in the history.
    fn move_to(&mut self, path: &Path, position: Position, utf16: bool, window: &mut Window, cx: &mut Context<Self>) {
        let suspended = self.navigation.suspended;
        self.navigation.suspended = true;
        self.open_file(path, true, window, cx);
        let editor = self.docs.active().filter(|doc| paths::same_path(&doc.path, path)).and_then(|doc| doc.editor()).cloned();
        if let Some(editor) = editor {
            editor.update(cx, |state, cx| {
                let position = if utf16 {
                    let line = state.text().slice_line(position.line as usize).to_string();
                    Position::new(position.line, crate::language_server::char_column(&line, position.character))
                } else {
                    position
                };
                state.set_cursor_position(position, window, cx);
            });
        }
        self.navigation.suspended = suspended;
    }

    /// Restore a location, reopening a closed document when needed. Missing files are skipped.
    pub fn navigate_history(&mut self, backward: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let current = self.current_location(cx);
        while let Some(location) = self.navigation.take(backward, current.clone()) {
            let open = self.docs.iter().any(|doc| !doc.is_diff() && paths::same_path(&doc.path, &location.path));
            if !open && !location.path.is_file() {
                continue;
            }
            self.move_to(&location.path, location.position, false, window, cx);
            if self.docs.active().is_some_and(|doc| paths::same_path(&doc.path, &location.path) && !doc.is_diff()) {
                cx.notify();
                return true;
            }
        }
        cx.notify();
        false
    }

    pub fn navigation_status(&self, cx: &App) -> Value {
        let current = self.current_location(cx);
        json!({
            "location": current.as_ref().map(|location| json!({
                "path": location.path,
                "line": location.position.line + 1,
                "column": location.position.character + 1,
            })),
            "can_go_back": self.navigation.back.iter().any(|location| Some(location) != current.as_ref()),
            "can_go_forward": self.navigation.forward.iter().any(|location| Some(location) != current.as_ref()),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use gpui_kit::component::input::Position;

    use super::{HISTORY_LIMIT, Location, NavigationHistory};

    fn location(path: &str, line: u32, column: u32) -> Location {
        Location { path: path.into(), position: Position::new(line, column) }
    }

    #[test]
    fn goes_back_and_forward_between_files_and_positions() {
        let mut history = NavigationHistory::default();
        let first = location("a.cs", 10, 4);
        let second = location("a.cs", 90, 8);
        let third = location("b.cs", 20, 2);
        history.record(first.clone());
        history.record(second.clone());
        assert_eq!(history.take(true, Some(third.clone())), Some(second.clone()));
        assert_eq!(history.take(true, Some(second.clone())), Some(first.clone()));
        assert_eq!(history.take(true, Some(first.clone())), None);
        assert_eq!(history.take(false, Some(first)), Some(second.clone()));
        assert_eq!(history.take(false, Some(second)), Some(third.clone()));
        assert_eq!(history.take(false, Some(third)), None);
    }

    #[test]
    fn new_navigation_discards_forward_history_and_duplicates() {
        let mut history = NavigationHistory::default();
        let first = location("a.cs", 1, 0);
        history.record(first.clone());
        history.record(first.clone());
        assert_eq!(history.back.len(), 1);
        history.take(true, Some(location("b.cs", 2, 0)));
        history.record(first);
        assert!(history.forward.is_empty());
    }

    #[test]
    fn restoration_does_not_record_new_jumps() {
        let mut history = NavigationHistory::default();
        history.suspended = true;
        history.record(location("a.cs", 1, 0));
        assert!(history.back.is_empty());
        assert!(history.forward.is_empty());
    }

    #[test]
    fn skips_the_current_location_and_retains_latest_entries() {
        let mut history = NavigationHistory::default();
        for line in 0..250 {
            history.record(location("a.cs", line, 0));
        }
        assert_eq!(history.back.len(), HISTORY_LIMIT);
        assert_eq!(history.back[0].position.line, 50);
        assert_eq!(history.take(true, Some(location("a.cs", 249, 0))), Some(location("a.cs", 248, 0)));
    }

    #[test]
    fn history_follows_file_and_directory_renames() {
        let mut history = NavigationHistory::default();
        history.record(location("old/a.cs", 2, 3));
        history.take(true, Some(location("old/b.cs", 4, 5)));
        history.back.push(location("old/a.cs", 2, 3));
        history.rename(Path::new("old"), Path::new("new"));
        assert_eq!(history.back[0].path, Path::new("new").join("a.cs"));
        assert_eq!(history.forward[0].path, Path::new("new").join("b.cs"));
    }

    #[test]
    fn projects_keep_independent_histories() {
        let mut first_project = NavigationHistory::default();
        let mut second_project = NavigationHistory::default();
        first_project.record(location("first/a.cs", 3, 4));
        second_project.record(location("second/b.cs", 5, 6));
        assert_eq!(first_project.take(true, Some(location("first/c.cs", 7, 8))), Some(location("first/a.cs", 3, 4)));
        assert_eq!(second_project.take(true, Some(location("second/d.cs", 9, 10))), Some(location("second/b.cs", 5, 6)));
    }
}
