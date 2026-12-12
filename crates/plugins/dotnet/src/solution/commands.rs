//! `dotnet` commands for build and run (executed inside terminal tabs).

use std::path::{Path, PathBuf};

use code_code_core::plugin::CommandLine;
use serde_json::Value;

use super::types::{Project, Solution};
use crate::toolchain::DOTNET;

/// One project to start, with the launch profile to use.
#[derive(Debug, Clone)]
pub struct RunTarget {
    pub name: String,
    pub project: PathBuf,
    pub dir: PathBuf,
    pub profile: Option<String>,
}

impl RunTarget {
    pub fn new(project: &Project, profile: Option<String>) -> Self {
        Self { name: project.name.clone(), project: project.path.clone(), dir: project.dir.clone(), profile }
    }
}

/// `dotnet build` for the given projects; several build at once through a
/// generated solution filter, so shared dependencies build once and in parallel.
pub fn build_command(solution: &Solution, projects: &[PathBuf], configuration: &str, rebuild: bool) -> anyhow::Result<CommandLine> {
    let target = match build_target(solution, projects) {
        BuildTarget::File(path) => path,
        BuildTarget::Filter(filter) => write_filter(&filter)?,
    };
    let mut args = vec!["build".to_string(), target.display().to_string(), "-c".into(), configuration.into(), "-nologo".into()];
    if rebuild {
        args.push("--no-incremental".into());
    }
    Ok(CommandLine::new(DOTNET, args))
}

/// `dotnet run --no-build` with the project's launch profile.
pub fn run_command(target: &RunTarget, configuration: &str) -> CommandLine {
    let mut args = vec![
        "run".to_string(),
        "--project".into(),
        target.project.display().to_string(),
        "--no-build".into(),
        "-c".into(),
        configuration.into(),
    ];
    if let Some(profile) = &target.profile {
        args.push("--launch-profile".into());
        args.push(profile.clone());
    }
    CommandLine::new(DOTNET, args)
}

/// What `dotnet build` is given.
enum BuildTarget {
    /// The solution, or one project.
    File(PathBuf),
    /// Several projects of the solution, through a solution filter still to write.
    Filter(SolutionFilter),
}

/// A solution filter (`startup.slnf`): the projects of a solution to build together.
struct SolutionFilter {
    /// The folder it goes into.
    dir: PathBuf,
    json: Value,
}

/// What building `projects` of the solution gives `dotnet build`: the solution when
/// there are none, the project when there is one (or no solution file to filter),
/// else a filter of them.
fn build_target(solution: &Solution, projects: &[PathBuf]) -> BuildTarget {
    match projects {
        [] => BuildTarget::File(solution.path.clone()),
        [one] => BuildTarget::File(one.clone()),
        [first, ..] if !solution.file.is_solution() => BuildTarget::File(first.clone()),
        many => {
            let rel = |p: &Path| -> String { p.strip_prefix(&solution.dir).unwrap_or(p).to_string_lossy().replace('/', "\\") };
            let json = serde_json::json!({
                "solution": {
                    "path": format!("..\\..\\{}", rel(&solution.path)),
                    "projects": many.iter().map(|p| rel(p)).collect::<Vec<_>>(),
                }
            });
            BuildTarget::Filter(SolutionFilter { dir: solution.dir.join(".vs").join("code-code"), json })
        }
    }
}

/// Write `filter` to its folder, and give the file's path.
fn write_filter(filter: &SolutionFilter) -> anyhow::Result<PathBuf> {
    std::fs::create_dir_all(&filter.dir)?;
    let path = filter.dir.join("startup.slnf");
    std::fs::write(&path, serde_json::to_string_pretty(&filter.json)?)?;
    Ok(path)
}
