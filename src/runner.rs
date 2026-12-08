//! `dotnet` commands for build and run (executed inside terminal tabs),
//! MSBuild diagnostic parsing and process-tree termination.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::solution::{Project, Solution};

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

/// Kill a process and all of its children (`dotnet run` starts the app as a child).
pub fn kill_tree(pid: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(0x0800_0000)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(unix)]
    {
        // `dotnet run` starts the app as a grandchild, so walk the whole tree; ask
        // politely first, then force whatever is still alive (like `taskkill /F`).
        let pids = descendants(pid);
        let signal = move |sig: &str| {
            let _ = Command::new("kill").arg(sig).args(&pids).stdout(Stdio::null()).stderr(Stdio::null()).status();
        };
        signal("-TERM");
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(2));
            signal("-KILL");
        });
    }
}

/// `pid` and every process below it, as strings ready for `kill`.
#[cfg(unix)]
fn descendants(pid: u32) -> Vec<String> {
    let table = Command::new("ps")
        .args(["-A", "-o", "pid=,ppid="])
        .stderr(Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let pairs: Vec<(u32, u32)> = table
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace().map(|n| n.parse().ok());
            Some((it.next()??, it.next()??))
        })
        .collect();
    let mut out = vec![pid];
    let mut i = 0;
    while i < out.len() {
        let parent = out[i];
        out.extend(pairs.iter().filter(|(_, pp)| *pp == parent).map(|(p, _)| *p));
        i += 1;
    }
    out.iter().map(u32::to_string).collect()
}

/// Parse `path(line,col): error CODE: message [project]` from MSBuild output.
pub fn parse_diagnostic(text: &str) -> Option<Diagnostic> {
    let (location, rest) = text.trim().split_once("): ")?;
    let (file, pos) = location.rsplit_once('(')?;
    let mut nums = pos.split(',').map(|n| n.trim().parse::<usize>().ok());
    let line = nums.next()??;
    let column = nums.next().flatten().unwrap_or(1);
    let (severity, rest) = rest.split_once(' ')?;
    if severity != "error" && severity != "warning" {
        return None;
    }
    let (code, message) = rest.split_once(": ").unwrap_or(("", rest));
    let message = message.rsplit_once(" [").map(|(m, _)| m).unwrap_or(message);
    Some(Diagnostic {
        file: PathBuf::from(file.trim()),
        line,
        column,
        is_error: severity == "error",
        code: code.to_string(),
        message: message.to_string(),
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Diagnostic {
    pub file: PathBuf,
    pub line: usize,
    pub column: usize,
    pub is_error: bool,
    pub code: String,
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_msbuild_diagnostics() {
        let d = parse_diagnostic(r"E:\src\Api\Program.cs(12,5): error CS1002: ; expected [E:\src\Api\Api.csproj]").unwrap();
        assert_eq!(d.line, 12);
        assert_eq!(d.column, 5);
        assert!(d.is_error);
        assert_eq!(d.code, "CS1002");
        assert_eq!(d.message, "; expected");
        assert!(parse_diagnostic("Build succeeded.").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn kill_tree_reaches_grandchildren() {
        // A process two levels down, like an app started from a terminal's shell.
        let mut parent = Command::new("sh").args(["-c", r#"sh -c 'sleep 60 & echo $!; wait'; :"#]).stdout(Stdio::piped()).spawn().unwrap();
        let mut line = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(parent.stdout.take().unwrap()), &mut line).unwrap();
        let grandchild = line.trim().to_string();
        kill_tree(parent.id());
        parent.wait().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        let alive = Command::new("kill").args(["-0", &grandchild]).stderr(Stdio::null()).status().unwrap().success();
        assert!(!alive, "grandchild {grandchild} survived");
    }
}
