//! What the debugger starts for a project: the program, arguments, folder and
//! environment that `dotnet run --launch-profile` would use.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context as _, anyhow, ensure};
use serde_json::Value;

use super::commands::RunTarget;
use super::solution::RunProfile;

#[derive(Debug, Clone, PartialEq)]
pub struct DebugLaunch {
    /// The built assembly (`.dll`).
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// Added to the IDE's own environment.
    pub env: BTreeMap<String, String>,
}

impl DebugLaunch {
    /// Ask MSBuild where the build put the project's program and where it runs.
    /// That takes a second or two, so call it off the UI thread.
    pub fn resolve(target: &RunTarget, profile: Option<&RunProfile>, configuration: &str) -> anyhow::Result<Self> {
        let properties = msbuild_properties(&target.project, configuration, &["TargetPath", "RunWorkingDirectory"])?;
        let property = |name: &str| properties.get(name).and_then(Value::as_str).filter(|v| !v.is_empty()).map(PathBuf::from);
        let program = property("TargetPath")
            .ok_or_else(|| anyhow!("MSBuild does not say where {} is built (projects with several target frameworks are not supported yet)", target.name))?;
        ensure!(program.is_file(), "{} is not built: {} is missing", target.name, program.display());
        let cwd = property("RunWorkingDirectory").unwrap_or_else(|| target.dir.clone());
        Ok(Self::new(program, cwd, profile))
    }

    fn new(program: PathBuf, cwd: PathBuf, profile: Option<&RunProfile>) -> Self {
        let mut env: BTreeMap<String, String> = profile.map(|p| p.environment.iter().cloned().collect()).unwrap_or_default();
        if let Some(profile) = profile {
            env.insert("DOTNET_LAUNCH_PROFILE".into(), profile.name.clone());
            if let Some(urls) = &profile.application_url {
                env.entry("ASPNETCORE_URLS".into()).or_insert_with(|| urls.clone());
            }
        }
        // The debugger reads the program's output through pipes; keep the colors it
        // would have in a terminal, which the output tab draws.
        env.entry("DOTNET_SYSTEM_CONSOLE_ALLOW_ANSI_COLOR_REDIRECTION".into()).or_insert_with(|| "1".into());
        let args = profile.and_then(|p| p.command_line_args.as_deref()).map(split_command_line).unwrap_or_default();
        Self { program, args, cwd, env }
    }
}

/// `dotnet msbuild -getProperty` for several properties at once.
fn msbuild_properties(project: &Path, configuration: &str, names: &[&str]) -> anyhow::Result<serde_json::Map<String, Value>> {
    let mut command = Command::new("dotnet");
    command.arg("msbuild").arg(project).arg(format!("-p:Configuration={configuration}")).arg("-nologo");
    command.args(names.iter().map(|name| format!("-getProperty:{name}")));
    command.env("DOTNET_CLI_TELEMETRY_OPTOUT", "1").stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(code_code_core::process::CREATE_NO_WINDOW);
    }
    let output = command.output().context("Could not run dotnet msbuild")?;
    let text = String::from_utf8_lossy(&output.stdout);
    ensure!(output.status.success(), "dotnet msbuild failed for {}: {}", project.display(), text.trim());
    let json: Value = serde_json::from_str(text.trim()).with_context(|| format!("Unexpected answer from dotnet msbuild: {}", text.trim()))?;
    match json.get("Properties") {
        Some(Value::Object(properties)) => Ok(properties.clone()),
        _ => Err(anyhow!("Unexpected answer from dotnet msbuild: {}", text.trim())),
    }
}

/// Split a launch profile's `commandLineArgs` into arguments: spaces separate
/// them unless quoted, and `\"` is a literal quote.
fn split_command_line(line: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_arg = false;
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'"') => {
                chars.next();
                current.push('"');
                in_arg = true;
            }
            '"' => {
                quoted = !quoted;
                in_arg = true;
            }
            c if c.is_whitespace() && !quoted => {
                if in_arg {
                    args.push(std::mem::take(&mut current));
                    in_arg = false;
                }
            }
            c => {
                current.push(c);
                in_arg = true;
            }
        }
    }
    if in_arg {
        args.push(current);
    }
    args
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{DebugLaunch, split_command_line};
    use crate::solution::solution::RunProfile;

    #[test]
    fn command_lines_split_on_unquoted_spaces() {
        assert_eq!(split_command_line(r#"--port 80  "a b" x\"y """#), ["--port", "80", "a b", "x\"y", ""]);
        assert!(split_command_line("   ").is_empty());
    }

    #[test]
    fn a_profile_sets_what_dotnet_run_sets() {
        let profile = RunProfile {
            name: "https".into(),
            launch_browser: true,
            launch_url: None,
            application_url: Some("https://localhost:7165;http://localhost:5284".into()),
            environment: vec![("ASPNETCORE_ENVIRONMENT".into(), "Development".into())],
            command_line_args: Some("--verbose".into()),
        };
        let launch = DebugLaunch::new(PathBuf::from("App.dll"), PathBuf::from("."), Some(&profile));
        assert_eq!(launch.env["ASPNETCORE_URLS"], "https://localhost:7165;http://localhost:5284");
        assert_eq!(launch.env["ASPNETCORE_ENVIRONMENT"], "Development");
        assert_eq!(launch.env["DOTNET_LAUNCH_PROFILE"], "https");
        assert_eq!(launch.args, ["--verbose"]);
    }

    #[test]
    fn the_profile_wins_over_its_application_url() {
        let profile = RunProfile {
            name: "http".into(),
            launch_browser: false,
            launch_url: None,
            application_url: Some("http://localhost:5000".into()),
            environment: vec![("ASPNETCORE_URLS".into(), "http://+:8080".into())],
            command_line_args: None,
        };
        let launch = DebugLaunch::new(PathBuf::from("App.dll"), PathBuf::from("."), Some(&profile));
        assert_eq!(launch.env["ASPNETCORE_URLS"], "http://+:8080");
        assert!(launch.args.is_empty());
    }
}
