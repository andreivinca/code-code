//! Where a project is in the list: the one a [`ProjectRef`] names, the one a caller names
//! by path, name or branch, or the one whose folder holds a path.

use std::path::Path;
use std::rc::Rc;

use super::{Ide, ProjectEntry, ProjectRef};
use crate::paths;
use crate::plugin::remote::RemoteWorkspace;

impl Ide {
    /// Where the project `project` names is in the list.
    pub fn index_of(&self, project: &ProjectRef) -> anyhow::Result<usize> {
        self.projects
            .iter()
            .position(|listed| listed.is(project.machine.as_deref(), &project.path))
            .ok_or_else(|| anyhow::anyhow!("{} is not open", project.path.display()))
    }

    /// What names the project whose original workspace is `workspace`.
    pub fn reference_of(&self, workspace: &Rc<dyn RemoteWorkspace>) -> anyhow::Result<ProjectRef> {
        let project = self.projects.iter().find(|project| project.remote().is_some_and(|remote| Rc::ptr_eq(remote, workspace)));
        project.map(ProjectEntry::reference).ok_or_else(|| anyhow::anyhow!("The project was closed"))
    }

    /// Where the project of this machine at `path` is in the list, if it is listed.
    pub fn index_here(&self, path: &Path) -> Option<usize> {
        self.projects.iter().position(|listed| listed.is(None, path))
    }

    /// Where the project `query` names is in the list: by its path, name or branch.
    pub fn find_project(&self, query: &str) -> anyhow::Result<usize> {
        find(&self.projects, query)
    }

    /// Find the same opening after a reorder. Reopening its path starts a new generation.
    pub fn project_by_generation(&self, generation: u64) -> anyhow::Result<usize> {
        self.projects.iter().position(|project| project.generation() == generation)
            .ok_or_else(|| anyhow::anyhow!("The project was closed"))
    }

    /// The project of `machine` (this one for `None`) whose folder holds `path`, the
    /// innermost one if several do.
    pub fn project_holding(&self, machine: Option<&str>, path: &Path) -> Option<usize> {
        let spelled = path.to_string_lossy();
        self.projects
            .iter()
            .enumerate()
            .filter(|(_, p)| p.is_on(machine))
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
    pub fn project_serving_chat(&self, machine: Option<&str>, dir: &Path) -> Option<usize> {
        self.project_holding(machine, dir).or_else(|| self.projects.iter().position(|project| project.is_on(machine)))
    }

    /// The project whose folder holds `path`, for a call that names no project: the
    /// innermost one of the only machine with a project holding it, `path` spelled as
    /// that machine spells its paths; `None` when no project holds it. Fails when
    /// projects of several machines hold it, naming them: the call is to say which.
    pub fn project_holding_on_any_machine(&self, path: &str) -> anyhow::Result<Option<usize>> {
        let mut machines: Vec<String> = self.projects.iter().filter_map(ProjectEntry::machine).collect();
        machines.sort();
        machines.dedup();
        let here = self.project_holding(None, &paths::normalize(Path::new(path)));
        let holders: Vec<usize> = here.into_iter().chain(machines.iter().filter_map(|machine| self.project_holding(Some(machine), Path::new(path)))).collect();
        match holders.as_slice() {
            [] => Ok(None),
            [ix] => Ok(Some(*ix)),
            several => {
                let candidates: Vec<String> = several
                    .iter()
                    .map(|&ix| format!("{} on {}", self.projects[ix].path.display(), self.projects[ix].machine().unwrap_or_else(|| "this machine".into())))
                    .collect();
                anyhow::bail!("{path} is in projects of several machines: {}. Say which with `project` or `machine`", candidates.join(", "))
            }
        }
    }
}

/// The project of `projects` that `query` names: this machine's at that path, else the one
/// of another machine at it, else the one of that name or on that branch.
fn find(projects: &[ProjectEntry], query: &str) -> anyhow::Result<usize> {
    let query_path = paths::canonical_or_normalized(Path::new(query));
    if let Some(here) = projects.iter().position(|project| project.is(None, &query_path)) {
        return Ok(here);
    }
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
    use crate::testing::RemoteStub;

    #[cfg(windows)]
    #[test]
    fn returned_project_paths_can_be_reused_with_either_slash_style() {
        let projects = vec![
            ProjectEntry::new(PathBuf::from(r"E:\code-code-test\main\src\App.slnx"), "dotnet", true),
            ProjectEntry::new(PathBuf::from(r"E:\code-code-test\feature\src\App.slnx"), "dotnet", true),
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
        let mut first = ProjectEntry::new(root.join("main").join("App.slnx"), "dotnet", true);
        let mut second = ProjectEntry::new(root.join("feature").join("App.slnx"), "dotnet", true);
        first.detail = "feature".into();
        second.detail = "feature".into();
        let path = second.path.clone();
        let projects = vec![first, second];
        assert_eq!(find(&projects, &path.to_string_lossy()).unwrap(), 1);
        assert!(find(&projects, "feature").is_err());
        assert!(find(&projects, "missing").is_err());
    }

    #[test]
    fn a_path_names_this_machines_project_before_another_machines() {
        let remote = |machine: &str| ProjectEntry::from_remote("remote", RemoteStub::project(machine, "/src/app"));
        let projects = vec![remote("workpc"), ProjectEntry::new("/src/app".into(), "folder", true)];
        assert_eq!(find(&projects, "/src/app").unwrap(), 1);
        let elsewhere = vec![remote("workpc"), remote("buildbox")];
        assert!(find(&elsewhere, "/src/app").unwrap_err().to_string().contains("several projects"));
    }
}
