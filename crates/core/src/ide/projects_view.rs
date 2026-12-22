//! How the Projects panel shows the list of projects and machines.

use std::path::Path;

use super::ProjectEntry;
use crate::machine_name::{is_under, reached_through};

/// How the Projects panel shows the list: a tree rooted at the machine whose Lead the Lead
/// panel shows, its projects, then each machine it added with its projects and the
/// machines that one added, as deep as they go.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectsView {
    /// Text a shown project has in its name, path, branch or machine; empty for any.
    /// Searching shows what matches in every machine of the tree, expanded or not.
    pub search: String,
    /// The machines whose projects and machines show under them, by name.
    pub expanded: Vec<String>,
}

impl ProjectsView {
    /// Whether the panel shows the project `name` at `path`, on git branch `branch`
    /// (or its plugin's detail), that runs on `machine` (`None` for this one), in the
    /// tree rooted at `root`, the machine whose Lead shows (`None` for this one).
    pub fn shows(&self, name: &str, path: &Path, branch: &str, machine: Option<&str>, root: Option<&str>) -> bool {
        let query = self.search.trim().to_lowercase();
        if query.is_empty() {
            return self.reveals(machine, root);
        }
        let texts = [name.to_string(), path.to_string_lossy().into_owned(), branch.to_string(), machine.unwrap_or_default().to_string()];
        is_under(machine, root) && texts.iter().any(|text| text.to_lowercase().contains(&query))
    }

    /// Whether the panel shows `project` in the tree rooted at `root`, the machine whose
    /// Lead shows (`None` for this one).
    pub fn shows_project(&self, project: &ProjectEntry, root: Option<&str>) -> bool {
        self.shows(project.name(), project.path(), project.detail(), project.machine().as_deref(), root)
    }

    /// Whether the projects of `machine` (`None` for this one) show in the tree rooted at
    /// `root`: it is the root, or it is expanded and so is every machine it is reached
    /// through, up to the root.
    pub fn reveals(&self, machine: Option<&str>, root: Option<&str>) -> bool {
        if machine == root {
            return true;
        }
        match machine {
            None => false,
            Some(name) => self.is_expanded(name) && self.reveals(reached_through(name), root),
        }
    }

    /// Whether the projects and machines of the machine `name` show under it.
    pub fn is_expanded(&self, name: &str) -> bool {
        self.expanded.iter().any(|expanded| expanded == name)
    }

    /// Show the projects and machines of the machine `name` under it.
    pub fn expand(&mut self, name: &str) {
        if !self.is_expanded(name) {
            self.expanded.push(name.to_string());
        }
    }

    /// Stop showing the projects and machines of the machine `name` under it.
    pub fn collapse(&mut self, name: &str) {
        self.expanded.retain(|expanded| expanded != name);
    }

    /// Expand the machine `name`, or collapse it when it is expanded.
    pub fn toggle(&mut self, name: &str) {
        if self.is_expanded(name) {
            self.collapse(name);
        } else {
            self.expand(name);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::ProjectsView;

    #[test]
    fn the_projects_view_narrows_by_search_across_machines() {
        let path = PathBuf::from("/src/Api.slnx");
        let search = |text: &str| ProjectsView { search: text.into(), ..ProjectsView::default() };
        assert!(search(" API ").shows("Api", &path, "main", None, None));
        assert!(search("feature/x").shows("Web", &PathBuf::from("/w"), "feature/x", Some("workpc"), None));
        assert!(search("buildbox").shows("Web", &PathBuf::from("/w"), "", Some("workpc/buildbox"), None));
        assert!(!search("nope").shows("Api", &path, "main", Some("workpc"), None));
        assert!(!search("Api").shows("Api", &path, "main", None, Some("workpc")));
        assert!(search("Api").shows("Api", &path, "main", Some("workpc/buildbox"), Some("workpc")));
    }

    #[test]
    fn a_machines_projects_show_once_it_and_the_machines_up_to_the_root_are_expanded() {
        let path = PathBuf::from("/src/Api.slnx");
        let expanded = |names: &[&str]| ProjectsView { expanded: names.iter().map(|name| name.to_string()).collect(), ..ProjectsView::default() };
        assert!(expanded(&[]).shows("Api", &path, "main", None, None));
        assert!(!expanded(&[]).shows("Api", &path, "main", Some("workpc"), None));
        assert!(expanded(&["workpc"]).shows("Api", &path, "main", Some("workpc"), None));
        assert!(!expanded(&["workpc/buildbox"]).shows("Api", &path, "main", Some("workpc/buildbox"), None));
        assert!(expanded(&["workpc", "workpc/buildbox"]).shows("Api", &path, "main", Some("workpc/buildbox"), None));
        assert!(expanded(&[]).shows("Api", &path, "main", Some("workpc"), Some("workpc")));
        assert!(!expanded(&["workpc"]).shows("Api", &path, "main", None, Some("workpc")));
        assert!(expanded(&["workpc/buildbox"]).shows("Api", &path, "main", Some("workpc/buildbox"), Some("workpc")));
    }
}
