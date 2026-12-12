//! `.slnLaunch` files: Visual Studio's multi-project launch profiles.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, anyhow, ensure};
use serde_json::{Value, json};
use code_code_core::paths::same_path;

use super::parse::{read_json_lenient, resolve};
use super::types::{LaunchProfile, Solution};

impl Solution {
    /// Resolve a runnable project by name or by a path relative to the solution.
    pub fn startable_project_named(&self, name: &str) -> anyhow::Result<usize> {
        let path = resolve(&self.dir, name);
        let by_path: Vec<_> = self.startable_projects().filter(|(_, project)| same_path(&project.path, &path)).map(|(ix, _)| ix).collect();
        let matches: Vec<_> = if by_path.is_empty() {
            self.startable_projects().filter(|(_, project)| project.name.eq_ignore_ascii_case(name)).map(|(ix, _)| ix).collect()
        } else {
            by_path
        };
        match matches.as_slice() {
            [ix] => Ok(*ix),
            [] => Err(anyhow!("Unknown or non-startable project '{name}' (see get_status startup_options)")),
            _ => Err(anyhow!("Project '{name}' is ambiguous; use its project file path")),
        }
    }

    /// Append a Visual Studio launch profile, preserving existing profiles and their fields.
    pub fn create_startup_configuration(&mut self, name: &str, projects: &[String]) -> anyhow::Result<PathBuf> {
        let name = name.trim();
        ensure!(!name.is_empty(), "The startup configuration name cannot be blank");
        ensure!(!projects.is_empty(), "Give at least one startup project");
        let mut selected = Vec::new();
        for project in projects {
            let ix = self.startable_project_named(project)?;
            ensure!(!selected.contains(&ix), "Startup project '{}' was listed more than once", self.projects[ix].name);
            selected.push(ix);
        }
        let [file, personal] = launch_files(&self.path);
        let mut shared = Vec::new();
        for candidate in [&file, &personal] {
            if !candidate.exists() {
                continue;
            }
            let value = read_json_lenient(candidate).ok_or_else(|| anyhow!("Cannot read launch profiles from {}; the file was not changed", candidate.display()))?;
            let items = value.as_array().ok_or_else(|| anyhow!("{} must contain a JSON array; the file was not changed", candidate.display()))?;
            ensure!(
                !items.iter().any(|item| item.get("Name").and_then(Value::as_str).is_some_and(|existing| existing.eq_ignore_ascii_case(name))),
                "Startup configuration '{name}' already exists"
            );
            if candidate == &file {
                shared = items.clone();
            }
        }
        let entries: Vec<_> = selected
            .iter()
            .map(|&ix| {
                let path = &self.projects[ix].path;
                let path = path.strip_prefix(&self.dir).unwrap_or(path).to_string_lossy().replace('\\', "/");
                json!({ "Path": path, "Action": "Start" })
            })
            .collect();
        shared.push(json!({ "Name": name, "Projects": entries }));
        let text = serde_json::to_string_pretty(&shared)? + "\n";
        fs::write(&file, text).with_context(|| format!("Could not save startup configuration to {}", file.display()))?;
        self.launch_profiles = read_launch_profiles(&self.path);
        Ok(file)
    }
}

/// The shared `<name>.slnLaunch` file of a solution and the user's `<name>.slnLaunch.user`.
pub fn launch_files(solution_path: &Path) -> [PathBuf; 2] {
    [solution_path.with_extension("slnLaunch"), solution_path.with_extension("slnLaunch.user")]
}

pub(super) fn read_launch_profiles(solution_path: &Path) -> Vec<LaunchProfile> {
    let dir = solution_path.parent().unwrap_or(Path::new("."));
    let mut out: Vec<LaunchProfile> = Vec::new();
    let mut seen = HashSet::new();
    for file in launch_files(solution_path) {
        let Some(Value::Array(items)) = read_json_lenient(&file) else {
            continue;
        };
        for item in items {
            let Some(name) = item.get("Name").and_then(Value::as_str) else {
                continue;
            };
            let projects: Vec<PathBuf> = item
                .get("Projects")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|p| {
                    let action = p.get("Action").and_then(Value::as_str).unwrap_or("Start");
                    action.starts_with("Start")
                })
                .filter_map(|p| p.get("Path").and_then(Value::as_str))
                .map(|rel| resolve(dir, rel))
                .collect();
            if seen.insert(name.to_string()) {
                out.push(LaunchProfile { name: name.to_string(), projects });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        dir: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
            let dir = std::env::temp_dir().join(format!("code-code-startup-{}-{nonce}", std::process::id()));
            for name in ["Api", "Worker", "Library"] {
                fs::create_dir_all(dir.join(name)).unwrap();
                let text = if name == "Library" {
                    "<Project />"
                } else {
                    "<Project><PropertyGroup><OutputType>Exe</OutputType></PropertyGroup></Project>"
                };
                fs::write(dir.join(name).join(format!("{name}.csproj")), text).unwrap();
            }
            fs::write(dir.join("App.slnx"), r#"<Solution><Project Path="Api/Api.csproj" /><Project Path="Worker/Worker.csproj" /><Project Path="Library/Library.csproj" /></Solution>"#).unwrap();
            Self { dir }
        }

        fn solution(&self) -> Solution {
            Solution::open(&self.dir.join("App.slnx")).unwrap()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let temp = std::env::temp_dir();
            assert!(self.dir.starts_with(&temp) && self.dir != temp);
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn creates_a_persistent_multi_project_profile_and_preserves_existing_fields() {
        let fixture = Fixture::new();
        fs::write(fixture.dir.join("App.slnLaunch"), r#"[{"Name":"Existing","Projects":[],"Extra":{"Keep":true}}]"#).unwrap();
        fs::write(fixture.dir.join("App.slnLaunch.user"), r#"[{"Name":"Personal","Projects":[]}]"#).unwrap();
        let mut solution = fixture.solution();
        let file = solution.create_startup_configuration(" API and Worker ", &["Api".into(), "Worker/Worker.csproj".into()]).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(saved[0]["Extra"]["Keep"], true);
        assert_eq!(saved[1]["Name"], "API and Worker");
        assert_eq!(saved[1]["Projects"][0], json!({ "Path": "Api/Api.csproj", "Action": "Start" }));
        assert_eq!(saved[1]["Projects"][1], json!({ "Path": "Worker/Worker.csproj", "Action": "Start" }));
        let reloaded = fixture.solution();
        assert_eq!(reloaded.launch_profiles.len(), 3);
        assert_eq!(reloaded.launch_profiles[1].projects, vec![reloaded.projects[0].path.clone(), reloaded.projects[1].path.clone()]);
        assert_eq!(solution.launch_profiles.len(), reloaded.launch_profiles.len());
    }

    #[test]
    fn rejects_duplicate_names_in_shared_and_user_files_without_changing_them() {
        let fixture = Fixture::new();
        let shared = fixture.dir.join("App.slnLaunch");
        let personal = fixture.dir.join("App.slnLaunch.user");
        let mut solution = fixture.solution();
        solution.create_startup_configuration("Web", &["Api".into()]).unwrap();
        fs::write(&personal, r#"[{"Name":"Personal","Projects":[]}]"#).unwrap();
        let original = fs::read(&shared).unwrap();
        let user_original = fs::read(&personal).unwrap();
        assert!(solution.create_startup_configuration("web", &["Api".into()]).is_err());
        assert!(solution.create_startup_configuration("personal", &["Api".into()]).is_err());
        assert_eq!(fs::read(shared).unwrap(), original);
        assert_eq!(fs::read(personal).unwrap(), user_original);
    }

    #[test]
    fn invalid_requests_do_not_create_a_launch_file() {
        let fixture = Fixture::new();
        let mut solution = fixture.solution();
        assert!(solution.create_startup_configuration(" ", &["Api".into()]).is_err());
        assert!(solution.create_startup_configuration("Empty", &[]).is_err());
        assert!(solution.create_startup_configuration("Unknown", &["Missing".into()]).is_err());
        assert!(solution.create_startup_configuration("Library", &["Library".into()]).is_err());
        assert!(solution.create_startup_configuration("Duplicate", &["Api".into(), "Api/Api.csproj".into()]).is_err());
        assert!(!fixture.dir.join("App.slnLaunch").exists());
        assert!(solution.launch_profiles.is_empty());
    }

    #[test]
    fn malformed_existing_launch_files_are_not_overwritten() {
        let fixture = Fixture::new();
        let mut solution = fixture.solution();
        let file = fixture.dir.join("App.slnLaunch");
        for text in ["broken json", "{}"] {
            fs::write(&file, text).unwrap();
            assert!(solution.create_startup_configuration("Web", &["Api".into()]).is_err());
            assert_eq!(fs::read_to_string(&file).unwrap(), text);
        }
    }

    #[test]
    fn project_paths_disambiguate_duplicate_names() {
        let fixture = Fixture::new();
        let mut solution = fixture.solution();
        solution.projects[1].name = "Api".into();
        assert!(solution.startable_project_named("Api").is_err());
        assert_eq!(solution.startable_project_named("Api/Api.csproj").unwrap(), 0);
        assert_eq!(solution.startable_project_named(&solution.projects[1].path.to_string_lossy()).unwrap(), 1);
    }
}
