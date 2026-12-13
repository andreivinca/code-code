//! Project lookup by canonical path, name or branch, shared by MCP selectors.

use std::path::Path;

use super::{Ide, ProjectEntry};
use crate::paths;

/// How callers name projects: by path, name or branch.
impl Ide {
    /// The index of the project `query` names, or of the active one when it names none.
    pub fn project_index(&self, query: Option<&str>) -> anyhow::Result<usize> {
        match query {
            Some(query) => self.find_project(query),
            None => self.active.ok_or_else(|| anyhow::anyhow!("No project is open in code-code")),
        }
    }

    pub fn find_project(&self, query: &str) -> anyhow::Result<usize> {
        find(&self.projects, query)
    }

    /// The project named by `query`, else the one whose folder holds `path` (the innermost
    /// one if several do), else the active one.
    pub fn project_for_path(&self, path: &Path, query: Option<&str>) -> anyhow::Result<usize> {
        if let Some(query) = query {
            return self.find_project(query);
        }
        self.projects
            .iter()
            .enumerate()
            .filter(|(_, p)| !p.is_remote())
            .filter_map(|(ix, p)| Some(p.dir()).filter(|dir| paths::relative_to(path, dir).is_some()).map(|dir| (ix, dir.as_os_str().len())))
            .max_by_key(|(_, len)| *len)
            .map(|(ix, _)| ix)
            .or(self.active)
            .ok_or_else(|| anyhow::anyhow!("No project is open"))
    }

    /// The project of `machine` (this one for `None`) whose folder holds `path`, the
    /// innermost one if several do.
    pub fn project_holding(&self, machine: Option<&str>, path: &Path) -> Option<usize> {
        let spelled = path.to_string_lossy();
        self.projects
            .iter()
            .enumerate()
            .filter(|(_, p)| p.remote().map(|remote| remote.location()).as_deref() == machine)
            .filter(|(_, p)| match machine {
                None => paths::relative_to(path, p.dir()).is_some(),
                Some(_) => paths::spelled_within(&spelled, &p.dir().to_string_lossy()),
            })
            .max_by_key(|(_, p)| p.dir().as_os_str().len())
            .map(|(ix, _)| ix)
    }

    /// The project whose terminals serve the chat of folder `dir` on `machine` (this one
    /// for `None`): the one holding the folder, else the first listed on that machine
    /// (the Lead's chat, in its home folder).
    pub fn chat_project(&self, machine: Option<&str>, dir: &Path) -> Option<usize> {
        self.project_holding(machine, dir)
            .or_else(|| self.projects.iter().position(|project| project.remote().map(|remote| remote.location()).as_deref() == machine))
    }

    /// The remote project whose folder holds `path` (the innermost one if several do).
    /// `path` is spelled the way that project's machine spells its paths.
    pub fn remote_project_for_path(&self, path: &str) -> Option<usize> {
        self.projects
            .iter()
            .enumerate()
            .filter(|(_, p)| p.is_remote() && paths::spelled_within(path, &p.dir().to_string_lossy()))
            .max_by_key(|(_, p)| p.dir().as_os_str().len())
            .map(|(ix, _)| ix)
    }
}

fn find(projects: &[ProjectEntry], query: &str) -> anyhow::Result<usize> {
    let query_path = paths::canonical_or_normalized(Path::new(query));
    let by_path: Vec<_> = projects.iter().enumerate().filter(|(_, project)| paths::same_path(&project.path, &query_path)).map(|(ix, _)| ix).collect();
    let matches: Vec<_> = if by_path.is_empty() {
        projects.iter().enumerate()
            .filter(|(_, project)| project.name.eq_ignore_ascii_case(query) || project.detail.eq_ignore_ascii_case(query))
            .map(|(ix, _)| ix).collect()
    } else {
        by_path
    };
    match matches.as_slice() {
        [ix] => Ok(*ix),
        [] => anyhow::bail!("No project '{query}'; see list_projects"),
        many => anyhow::bail!(
            "'{query}' matches several projects; use the path: {}",
            many.iter().map(|&ix| projects[ix].path.display().to_string()).collect::<Vec<_>>().join(", ")
        ),
    }
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    use std::path::PathBuf;

    use super::{ProjectEntry, find};

    #[cfg(windows)]
    #[test]
    fn returned_project_paths_can_be_reused_with_either_slash_style() {
        let projects = vec![
            ProjectEntry::new(PathBuf::from(r"E:\code-code-test\main\src\App.slnx"), "dotnet"),
            ProjectEntry::new(PathBuf::from(r"E:\code-code-test\feature\src\App.slnx"), "dotnet"),
        ];
        for query in [
            r"E:\code-code-test\feature\src\App.slnx",
            "E:/code-code-test/feature/src/App.slnx",
            "e:/CODE-CODE-TEST/feature/src/./nested/../App.slnx",
        ] {
            assert_eq!(find(&projects, query).unwrap(), 1, "{query}");
        }
        assert!(find(&projects, "App").unwrap_err().to_string().contains("several projects"));
    }

    #[test]
    fn exact_paths_take_precedence_over_names_and_ambiguous_branches() {
        let root = std::env::temp_dir().join("code-code-selector-fixture");
        let mut first = ProjectEntry::new(root.join("main").join("App.slnx"), "dotnet");
        let mut second = ProjectEntry::new(root.join("feature").join("App.slnx"), "dotnet");
        first.detail = "feature".into();
        second.detail = "feature".into();
        let path = second.path.clone();
        let projects = vec![first, second];
        assert_eq!(find(&projects, &path.to_string_lossy()).unwrap(), 1);
        assert!(find(&projects, "feature").is_err());
        assert!(find(&projects, "missing").is_err());
    }
}
