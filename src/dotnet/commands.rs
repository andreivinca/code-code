//! `dotnet` commands for build and run (executed inside terminal tabs).

use std::path::{Path, PathBuf};

use super::solution::{Project, Solution};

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
pub fn build_command(solution: &Solution, projects: &[PathBuf], configuration: &str, rebuild: bool) -> anyhow::Result<(String, Vec<String>)> {
    let target = build_target(solution, projects)?;
    let mut args = vec!["build".to_string(), target.display().to_string(), "-c".into(), configuration.into(), "-nologo".into()];
    if rebuild {
        args.push("--no-incremental".into());
    }
    Ok(("dotnet".into(), args))
}

/// `dotnet run --no-build` with the project's launch profile.
pub fn run_command(target: &RunTarget, configuration: &str) -> (String, Vec<String>) {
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
    ("dotnet".into(), args)
}

fn build_target(solution: &Solution, projects: &[PathBuf]) -> anyhow::Result<PathBuf> {
    match projects {
        [] => Ok(solution.path.clone()),
        [one] => Ok(one.clone()),
        many => {
            let is_solution = matches!(
                solution.path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref(),
                Some("sln" | "slnx")
            );
            if !is_solution {
                return Ok(many[0].clone());
            }
            let dir = solution.dir.join(".vs").join("code-code");
            std::fs::create_dir_all(&dir)?;
            let rel = |p: &Path| -> String { p.strip_prefix(&solution.dir).unwrap_or(p).to_string_lossy().replace('/', "\\") };
            let filter = serde_json::json!({
                "solution": {
                    "path": format!("..\\..\\{}", rel(&solution.path)),
                    "projects": many.iter().map(|p| rel(p)).collect::<Vec<_>>(),
                }
            });
            let path = dir.join("startup.slnf");
            std::fs::write(&path, serde_json::to_string_pretty(&filter)?)?;
            Ok(path)
        }
    }
}
