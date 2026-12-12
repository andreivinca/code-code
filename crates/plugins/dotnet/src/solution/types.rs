//! Reads .NET solution metadata: `.sln`/`.slnx` structure, project kinds,
//! `launchSettings.json` run profiles and `.slnLaunch` multi-project profiles.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow};
use code_code_core::paths::{extension, same_path, strip_unc};

use super::launch::read_launch_profiles;
use super::project::read_project;
use super::sln::parse_sln;
use super::slnx::parse_slnx;

/// What a path opens as, by its extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SolutionFile {
    Sln,
    Slnx,
    /// A single project file (`.csproj`).
    Project,
}

impl SolutionFile {
    /// What `path` opens as; `None` when it is no solution or project file.
    pub fn of(path: &Path) -> Option<Self> {
        match extension(path).as_str() {
            "slnx" => Some(Self::Slnx),
            "sln" => Some(Self::Sln),
            ext if ext.ends_with("proj") => Some(Self::Project),
            _ => None,
        }
    }

    /// Whether it is a solution, and not a single project.
    pub fn is_solution(self) -> bool {
        matches!(self, Self::Sln | Self::Slnx)
    }
}

#[derive(Debug, Clone)]
pub struct Solution {
    pub path: PathBuf,
    /// What `path` is.
    pub file: SolutionFile,
    pub dir: PathBuf,
    pub name: String,
    pub root: Vec<SlnNode>,
    pub projects: Vec<Project>,
    pub configurations: Vec<String>,
    /// Multi-project launch profiles from `<name>.slnLaunch` and `<name>.slnLaunch.user`.
    pub launch_profiles: Vec<LaunchProfile>,
}

#[derive(Debug, Clone)]
pub enum SlnNode {
    Folder { name: String, children: Vec<SlnNode> },
    Project(usize),
    File(PathBuf),
}

#[derive(Debug, Clone)]
pub struct Project {
    pub name: String,
    pub path: PathBuf,
    pub dir: PathBuf,
    pub sdk: String,
    pub output_type: String,
    pub is_test: bool,
    pub startable: bool,
    pub profiles: Vec<RunProfile>,
    /// `ActiveDebugProfile` from the `.csproj.user` file written by Visual Studio.
    pub active_profile: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RunProfile {
    pub name: String,
    pub launch_browser: bool,
    pub launch_url: Option<String>,
    pub application_url: Option<String>,
    /// `environmentVariables`.
    pub environment: Vec<(String, String)>,
    pub command_line_args: Option<String>,
}

impl RunProfile {
    /// The URL to open when a web project starts, if its launch profile asks for a browser.
    pub fn browser_url(&self) -> Option<String> {
        if !self.launch_browser {
            return None;
        }
        let base = self
            .application_url
            .as_deref()
            .and_then(|u| u.split(';').next())?
            .trim_end_matches('/')
            .replace("0.0.0.0", "localhost")
            .replace("[::]", "localhost")
            .replace("//*", "//localhost")
            .replace("//+", "//localhost");
        Some(match self.launch_url.as_deref().filter(|u| !u.is_empty()) {
            Some(path) if path.starts_with("http") => path.to_string(),
            Some(path) => format!("{base}/{}", path.trim_start_matches('/')),
            None => base,
        })
    }
}

#[derive(Debug, Clone)]
pub struct LaunchProfile {
    pub name: String,
    pub projects: Vec<PathBuf>,
}

impl Solution {
    /// Open a `.sln`, `.slnx` or a single project file. A directory opens the
    /// solution inside it (preferring `.slnx`).
    pub fn open(path: &Path) -> Result<Self> {
        let path = if path.is_dir() {
            find_solution_in(path)?
        } else {
            path.to_path_buf()
        };
        let path = fs::canonicalize(&path).map(strip_unc).unwrap_or(path);
        let mut solution = match SolutionFile::of(&path) {
            Some(SolutionFile::Slnx) => parse_slnx(&path)?,
            Some(SolutionFile::Sln) => parse_sln(&path)?,
            Some(SolutionFile::Project) => single_project(&path),
            None => return Err(anyhow!("Not a solution or project: {}", path.display())),
        };
        solution.launch_profiles = read_launch_profiles(&solution.path);
        if solution.configurations.is_empty() {
            solution.configurations = vec!["Debug".into(), "Release".into()];
        }
        Ok(solution)
    }

    pub fn project_by_path(&self, path: &Path) -> Option<usize> {
        self.projects.iter().position(|p| same_path(&p.path, path))
    }

    pub fn startable_projects(&self) -> impl Iterator<Item = (usize, &Project)> {
        self.projects.iter().enumerate().filter(|(_, p)| p.startable)
    }
}

fn find_solution_in(dir: &Path) -> Result<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| SolutionFile::of(p).is_some_and(SolutionFile::is_solution))
        .collect();
    found.sort_by_key(|p| (SolutionFile::of(p) != Some(SolutionFile::Slnx), p.clone()));
    found.into_iter().next().ok_or_else(|| anyhow!("No .sln or .slnx found in {}", dir.display()))
}

pub(super) fn solution_shell(path: &Path, file: SolutionFile) -> Solution {
    let dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Solution").to_string();
    Solution {
        path: path.to_path_buf(),
        file,
        dir,
        name,
        root: Vec::new(),
        projects: Vec::new(),
        configurations: Vec::new(),
        launch_profiles: Vec::new(),
    }
}

fn single_project(path: &Path) -> Solution {
    let mut solution = solution_shell(path, SolutionFile::Project);
    solution.projects.push(read_project(path, None));
    solution.root.push(SlnNode::Project(0));
    solution
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("code-code-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        strip_unc(fs::canonicalize(&dir).unwrap())
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn parses_slnx_folders_projects_and_launch_profiles() {
        let dir = temp_dir("slnx");
        write(&dir.join("Api/Api.csproj"), r#"<Project Sdk="Microsoft.NET.Sdk.Web"><PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup></Project>"#);
        write(&dir.join("Lib/Lib.csproj"), r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
        write(&dir.join("Worker/Worker.csproj"), r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><OutputType>Exe</OutputType></PropertyGroup></Project>"#);
        write(&dir.join("Tests/Tests.csproj"), r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="Microsoft.NET.Test.Sdk" Version="18.0.1" /></ItemGroup></Project>"#);
        write(&dir.join("Api/Properties/launchSettings.json"), r#"{ "profiles": { "http": { "commandName": "Project", "launchBrowser": true, "launchUrl": "swagger", "applicationUrl": "http://localhost:5191" }, "IIS Express": { "commandName": "IISExpress" } } }"#);
        write(&dir.join("App.slnx"), r#"<Solution>
  <Folder Name="/Services/" >
    <Project Path="Lib/Lib.csproj" />
  </Folder>
  <Folder Name="/Services/Workers/">
    <Project Path="Worker/Worker.csproj" />
  </Folder>
  <Folder Name="/Solution Items/">
    <File Path=".editorconfig" />
  </Folder>
  <Project Path="Api/Api.csproj" />
  <Project Path="Tests/Tests.csproj" />
</Solution>"#);
        write(&dir.join("App.slnLaunch"), r#"[{ "Name": "Web", "Projects": [ { "Path": "Api\\Api.csproj", "Action": "Start" }, { "Path": "Worker\\Worker.csproj", "Action": "Start" } ] }]"#);
        write(&dir.join("App.slnLaunch.user"), r#"[{ "Name": "Only Api", "Projects": [ { "Path": "Api\\Api.csproj", "Action": "Start" } ] }]"#);

        let s = Solution::open(&dir.join("App.slnx")).unwrap();
        assert_eq!(s.name, "App");
        assert_eq!(s.projects.len(), 4);
        assert_eq!(s.configurations, vec!["Debug", "Release"]);
        let names: Vec<_> = s.startable_projects().map(|(_, p)| p.name.as_str()).collect();
        assert_eq!(names, vec!["Worker", "Api", "Tests"]);
        let api = &s.projects[s.project_by_path(&dir.join("Api").join("Api.csproj")).unwrap()];
        assert_eq!(api.profiles.len(), 1);
        assert_eq!(api.profiles[0].launch_url.as_deref(), Some("swagger"));
        assert_eq!(s.launch_profiles.len(), 2);
        assert_eq!(s.launch_profiles[0].name, "Web");
        assert_eq!(s.launch_profiles[0].projects.len(), 2);
        // /Services/ contains Workers folder and Lib project.
        match &s.root[0] {
            SlnNode::Folder { name, children } => {
                assert_eq!(name, "Services");
                assert!(matches!(&children[0], SlnNode::Folder { name, .. } if name == "Workers"));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn parses_classic_sln() {
        let dir = temp_dir("sln");
        write(&dir.join("Api/Api.csproj"), r#"<Project Sdk="Microsoft.NET.Sdk.Web"></Project>"#);
        write(&dir.join("App.sln"), "
Microsoft Visual Studio Solution File, Format Version 12.00
Project(\"{2150E333-8FDC-42A3-9474-1A3956D46DE8}\") = \"Web\", \"Web\", \"{11111111-1111-1111-1111-111111111111}\"
	ProjectSection(SolutionItems) = preProject
		README.md = README.md
	EndProjectSection
EndProject
Project(\"{FAE04EC0-301F-11D3-BF4B-00C04F79EFBC}\") = \"Api\", \"Api\\Api.csproj\", \"{22222222-2222-2222-2222-222222222222}\"
EndProject
Global
	GlobalSection(SolutionConfigurationPlatforms) = preSolution
		Debug|Any CPU = Debug|Any CPU
		Release|Any CPU = Release|Any CPU
	EndGlobalSection
	GlobalSection(NestedProjects) = preSolution
		{22222222-2222-2222-2222-222222222222} = {11111111-1111-1111-1111-111111111111}
	EndGlobalSection
EndGlobal
");
        let s = Solution::open(&dir.join("App.sln")).unwrap();
        assert_eq!(s.configurations, vec!["Debug", "Release"]);
        assert_eq!(s.projects.len(), 1);
        assert!(s.projects[0].startable);
        match &s.root[0] {
            SlnNode::Folder { name, children } => {
                assert_eq!(name, "Web");
                assert!(matches!(children[0], SlnNode::Project(0)));
                assert!(matches!(&children[1], SlnNode::File(p) if p.ends_with("README.md")));
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}
