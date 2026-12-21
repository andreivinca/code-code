//! Back and Forward through editor locations, shared by keyboard and MCP navigation.

use std::path::{Path, PathBuf};

use lsp_types::{Position, Uri};

use super::Workspace;
use crate::language_server::path_from_uri;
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
        let (source, destination) = if backward {
            (&mut self.back, &mut self.forward)
        } else {
            (&mut self.forward, &mut self.back)
        };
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

/// Where the caret is, and whether Back and Forward have somewhere to go.
pub struct NavigationStatus {
    /// The active document's path and the caret's one-based line and column.
    pub location: Option<(PathBuf, u32, u32)>,
    pub can_go_back: bool,
    pub can_go_forward: bool,
}

impl Workspace {
    fn current_location(&self) -> Option<Location> {
        let doc = self.docs.tabs.active().filter(|doc| !doc.is_diff())?;
        Some(Location { path: doc.path.clone(), position: doc.cursor() })
    }

    pub(super) fn remember_location(&mut self) {
        if let Some(location) = self.current_location() {
            self.navigation.record(location);
        }
    }

    /// Open a character or UTF-16 position as one jump, without recording an intermediate tab location.
    pub fn open_position(&mut self, path: &Path, position: Position, utf16: bool) {
        let previous = self.current_location();
        self.move_to(path, position, utf16);
        if self.current_location() != previous && let Some(previous) = previous {
            self.navigation.record(previous);
        }
    }

    /// Open the file `uri` names at the protocol position `position`, as one jump.
    /// URIs of other schemes name no file and open nothing.
    pub fn open_uri(&mut self, uri: &Uri, position: Position) {
        if let Some(path) = path_from_uri(uri) {
            self.open_position(&path, position, true);
        }
    }

    /// Put the caret at `position` in `path`, recording nothing in the history.
    fn move_to(&mut self, path: &Path, position: Position, utf16: bool) {
        let suspended = self.navigation.suspended;
        self.navigation.suspended = true;
        self.open_file(path, true);
        let active = self.docs.tabs.active_index().filter(|&ix| self.docs[ix].is_file(path));
        if let Some(ix) = active {
            let id = self.docs[ix].id();
            if self.docs[ix].file_view().is_some() {
                let _ = self.set_file_view(id, super::FileView::Source);
            }
            self.move_cursor(ix, position, utf16);
        }
        self.navigation.suspended = suspended;
    }

    /// Restore a location, reopening a closed document when needed. Missing files are skipped.
    pub fn navigate_history(&mut self, backward: bool) -> bool {
        let current = self.current_location();
        while let Some(location) = self.navigation.take(backward, current.clone()) {
            let open = self.docs.iter().any(|doc| doc.is_file(&location.path));
            if !open && !location.path.is_file() {
                continue;
            }
            self.move_to(&location.path, location.position, false);
            if self.docs.tabs.active().is_some_and(|doc| doc.is_file(&location.path)) {
                self.changed();
                return true;
            }
        }
        self.changed();
        false
    }

    pub fn navigation_status(&self) -> NavigationStatus {
        let current = self.current_location();
        NavigationStatus {
            location: current.as_ref().map(|location| (location.path.clone(), location.position.line + 1, location.position.character + 1)),
            can_go_back: self.navigation.back.iter().any(|location| Some(location) != current.as_ref()),
            can_go_forward: self.navigation.forward.iter().any(|location| Some(location) != current.as_ref()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use lsp_types::Position;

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
        let mut history = NavigationHistory { suspended: true, ..NavigationHistory::default() };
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
