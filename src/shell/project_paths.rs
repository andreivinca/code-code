//! Project lookup by canonical path, name or branch, shared by MCP selectors.

use std::path::Path;

use super::Project;
use crate::paths;

pub(super) fn find(projects: &[Project], query: &str) -> anyhow::Result<usize> {
    let query_path = paths::canonical(Path::new(query)).unwrap_or_else(|| paths::normalize(Path::new(query)));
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
    use std::path::PathBuf;

    use super::{Project, find};
    use crate::project::ProjectKind;

    #[cfg(windows)]
    #[test]
    fn returned_project_paths_can_be_reused_with_either_slash_style() {
        let projects = vec![
            Project::new(PathBuf::from(r"E:\code-code-test\main\src\App.slnx"), ProjectKind::DotNet),
            Project::new(PathBuf::from(r"E:\code-code-test\feature\src\App.slnx"), ProjectKind::DotNet),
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
        let mut first = Project::new(root.join("main").join("App.slnx"), ProjectKind::DotNet);
        let mut second = Project::new(root.join("feature").join("App.slnx"), ProjectKind::DotNet);
        first.detail = "feature".into();
        second.detail = "feature".into();
        let path = second.path.clone();
        let projects = vec![first, second];
        assert_eq!(find(&projects, &path.to_string_lossy()).unwrap(), 1);
        assert!(find(&projects, "feature").is_err());
        assert!(find(&projects, "missing").is_err());
    }
}
