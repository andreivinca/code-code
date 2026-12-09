//! What F5 starts in a solution: a `.slnLaunch` profile, or a single project.

use std::path::Path;

use crate::solution::Solution;

#[derive(Clone, Debug, PartialEq)]
pub enum Startup {
    Profile(String),
    /// A project, by its index in the solution.
    Project(usize),
}

impl Startup {
    /// Marks a saved startup that is a project's path rather than a profile's name.
    const PROJECT_PREFIX: &'static str = "project:";

    /// The startup as the state file keeps it.
    pub fn to_saved(&self, solution: &Solution) -> String {
        match self {
            Startup::Profile(name) => name.clone(),
            Startup::Project(ix) => format!("{}{}", Self::PROJECT_PREFIX, solution.projects[*ix].path.display()),
        }
    }

    /// The startup a state file names, if the solution still has it.
    fn from_saved(saved: &str, solution: &Solution) -> Option<Self> {
        match saved.strip_prefix(Self::PROJECT_PREFIX) {
            Some(p) => solution.project_by_path(Path::new(p)).map(Startup::Project),
            None => solution.launch_profiles.iter().any(|l| l.name == saved).then(|| Startup::Profile(saved.to_string())),
        }
    }

    /// The startup to begin with: the saved one, else the first launch profile,
    /// else the first project that can start.
    pub fn restore(saved: Option<&str>, solution: &Solution) -> Option<Self> {
        saved
            .and_then(|s| Self::from_saved(s, solution))
            .or_else(|| solution.launch_profiles.first().map(|l| Startup::Profile(l.name.clone())))
            .or_else(|| solution.startable_projects().next().map(|(i, _)| Startup::Project(i)))
    }
}
