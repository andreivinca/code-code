//! Reads .NET solution metadata: `.sln`/`.slnx` structure, project kinds,
//! `launchSettings.json` run profiles and `.slnLaunch` multi-project profiles.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, anyhow};
use quick_xml::Reader;
use quick_xml::events::Event;
use serde_json::Value;

const SOLUTION_FOLDER_TYPE: &str = "2150E333-8FDC-42A3-9474-1A3956D46DE8";

#[derive(Debug, Clone)]
pub struct Solution {
    pub path: PathBuf,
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
        let path = if path.is_dir() { find_solution_in(path)? } else { path.to_path_buf() };
        let path = fs::canonicalize(&path).map(strip_unc).unwrap_or(path);
        let ext = extension(&path);
        let mut solution = match ext.as_str() {
            "slnx" => parse_slnx(&path)?,
            "sln" => parse_sln(&path)?,
            e if e.ends_with("proj") => single_project(&path),
            _ => return Err(anyhow!("Not a solution or project: {}", path.display())),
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
        .filter(|p| matches!(extension(p).as_str(), "slnx" | "sln"))
        .collect();
    found.sort_by_key(|p| (extension(p) != "slnx", p.clone()));
    found.into_iter().next().ok_or_else(|| anyhow!("No .sln or .slnx found in {}", dir.display()))
}

fn extension(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase()
}

fn strip_unc(path: PathBuf) -> PathBuf {
    let s = path.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => path,
    }
}

pub fn same_path(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
    } else {
        a == b
    }
}

/// Solution files always use `\`; make the path native and absolute.
fn resolve(base: &Path, rel: &str) -> PathBuf {
    let native = rel.replace(['\\', '/'], std::path::MAIN_SEPARATOR_STR);
    let mut out = PathBuf::new();
    for part in base.join(native).components() {
        match part {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn solution_shell(path: &Path) -> Solution {
    let dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Solution").to_string();
    Solution {
        path: path.to_path_buf(),
        dir,
        name,
        root: Vec::new(),
        projects: Vec::new(),
        configurations: Vec::new(),
        launch_profiles: Vec::new(),
    }
}

fn single_project(path: &Path) -> Solution {
    let mut solution = solution_shell(path);
    solution.projects.push(read_project(path, None));
    solution.root.push(SlnNode::Project(0));
    solution
}

// ---------------------------------------------------------------- .slnx

fn parse_slnx(path: &Path) -> Result<Solution> {
    let text = fs::read_to_string(path).with_context(|| format!("Reading {}", path.display()))?;
    let mut solution = solution_shell(path);
    let mut reader = Reader::from_str(&text);
    // Stack of solution folder paths ("/A/B/") we are currently inside.
    let mut folder_stack: Vec<String> = Vec::new();
    let mut folders: Vec<(String, Vec<SlnNode>)> = Vec::new();
    let mut in_configurations = false;

    fn folder_entry<'a>(folders: &'a mut Vec<(String, Vec<SlnNode>)>, name: &str) -> &'a mut Vec<SlnNode> {
        if let Some(ix) = folders.iter().position(|(n, _)| n == name) {
            &mut folders[ix].1
        } else {
            folders.push((name.to_string(), Vec::new()));
            &mut folders.last_mut().unwrap().1
        }
    }

    loop {
        let event = reader.read_event()?;
        let (element, is_empty) = match &event {
            Event::Start(e) => (Some(e.clone()), false),
            Event::Empty(e) => (Some(e.clone()), true),
            Event::End(e) => {
                match e.name().as_ref() {
                    b"Folder" => {
                        folder_stack.pop();
                    }
                    b"Configurations" => in_configurations = false,
                    _ => {}
                }
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        let Some(e) = element else { continue };
        let attr = |name: &[u8]| -> Option<String> {
            e.attributes().flatten().find(|a| a.key.as_ref() == name).and_then(|a| a.unescape_value().ok().map(|v| v.to_string()))
        };
        match e.name().as_ref() {
            b"Folder" => {
                let name = attr(b"Name").unwrap_or_default();
                folder_entry(&mut folders, &name);
                if !is_empty {
                    folder_stack.push(name);
                }
            }
            b"Project" => {
                if let Some(rel) = attr(b"Path") {
                    let ix = solution.projects.len();
                    solution.projects.push(read_project(&resolve(&solution.dir, &rel), attr(b"DisplayName")));
                    match folder_stack.last() {
                        Some(f) => folder_entry(&mut folders, f).push(SlnNode::Project(ix)),
                        None => solution.root.push(SlnNode::Project(ix)),
                    }
                }
            }
            b"File" => {
                if let Some(rel) = attr(b"Path") {
                    let file = SlnNode::File(resolve(&solution.dir, &rel));
                    match folder_stack.last() {
                        Some(f) => folder_entry(&mut folders, f).push(file),
                        None => solution.root.push(file),
                    }
                }
            }
            b"Configurations" => in_configurations = !is_empty,
            b"BuildType" if in_configurations => {
                if let Some(name) = attr(b"Name") {
                    solution.configurations.push(name);
                }
            }
            _ => {}
        }
    }

    // Folder names are full paths ("/Services/Workers/"); nest them.
    let mut roots = nest_folders(folders);
    roots.append(&mut solution.root);
    solution.root = roots;
    Ok(solution)
}

fn nest_folders(folders: Vec<(String, Vec<SlnNode>)>) -> Vec<SlnNode> {
    #[derive(Default)]
    struct Tmp {
        children: Vec<(String, Tmp)>,
        items: Vec<SlnNode>,
    }
    fn get<'a>(node: &'a mut Tmp, parts: &[&str]) -> &'a mut Tmp {
        let Some((first, rest)) = parts.split_first() else { return node };
        let ix = match node.children.iter().position(|(n, _)| n == first) {
            Some(ix) => ix,
            None => {
                node.children.push((first.to_string(), Tmp::default()));
                node.children.len() - 1
            }
        };
        get(&mut node.children[ix].1, rest)
    }
    fn into_nodes(tmp: Tmp) -> Vec<SlnNode> {
        let mut out: Vec<SlnNode> = tmp
            .children
            .into_iter()
            .map(|(name, t)| SlnNode::Folder { name, children: into_nodes(t) })
            .collect();
        out.extend(tmp.items);
        out
    }
    let mut root = Tmp::default();
    for (name, items) in folders {
        let parts: Vec<&str> = name.split('/').filter(|s| !s.is_empty()).collect();
        get(&mut root, &parts).items.extend(items);
    }
    into_nodes(root)
}

// ---------------------------------------------------------------- .sln

fn parse_sln(path: &Path) -> Result<Solution> {
    let text = fs::read_to_string(path).with_context(|| format!("Reading {}", path.display()))?;
    let mut solution = solution_shell(path);

    enum Entry {
        Folder { name: String, files: Vec<PathBuf> },
        Project(usize),
    }
    let mut entries: Vec<(String, Entry)> = Vec::new(); // (guid, entry)
    let mut nested: HashMap<String, String> = HashMap::new(); // child -> parent
    let mut configurations: Vec<String> = Vec::new();
    let mut section = "";

    for raw in text.lines() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix("Project(\"{") {
            // Project("{TYPE}") = "Name", "Path", "{GUID}"
            let type_guid = rest.split('}').next().unwrap_or_default().to_ascii_uppercase();
            let parts: Vec<&str> = line.split('"').collect();
            if parts.len() >= 8 {
                let (name, rel, guid) = (parts[3], parts[5], parts[7].to_ascii_uppercase());
                if type_guid == SOLUTION_FOLDER_TYPE {
                    entries.push((guid, Entry::Folder { name: name.to_string(), files: Vec::new() }));
                } else if rel.to_ascii_lowercase().contains("proj") {
                    let ix = solution.projects.len();
                    solution.projects.push(read_project(&resolve(&solution.dir, rel), Some(name.to_string())));
                    entries.push((guid, Entry::Project(ix)));
                }
            }
            continue;
        }
        if line.starts_with("ProjectSection(SolutionItems)") {
            section = "items";
            continue;
        }
        if line.starts_with("GlobalSection(NestedProjects)") {
            section = "nested";
            continue;
        }
        if line.starts_with("GlobalSection(SolutionConfigurationPlatforms)") {
            section = "configs";
            continue;
        }
        if line.starts_with("EndProjectSection") || line.starts_with("EndGlobalSection") {
            section = "";
            continue;
        }
        let Some((left, right)) = line.split_once(" = ") else { continue };
        match section {
            "items" => {
                if let Some((_, Entry::Folder { files, .. })) = entries.last_mut() {
                    files.push(resolve(&solution.dir, left.trim()));
                }
            }
            "nested" => {
                nested.insert(left.trim().to_ascii_uppercase(), right.trim().to_ascii_uppercase());
            }
            "configs" => {
                let config = left.split('|').next().unwrap_or_default().trim().to_string();
                if !config.is_empty() && !configurations.contains(&config) {
                    configurations.push(config);
                }
            }
            _ => {}
        }
    }

    // Build the folder tree from the nesting map.
    fn build(guid: &str, entries: &[(String, Entry)], nested: &HashMap<String, String>) -> Option<SlnNode> {
        let (_, entry) = entries.iter().find(|(g, _)| g == guid)?;
        Some(match entry {
            Entry::Project(ix) => SlnNode::Project(*ix),
            Entry::Folder { name, files } => {
                let mut children: Vec<SlnNode> = entries
                    .iter()
                    .filter(|(g, _)| nested.get(g).map(String::as_str) == Some(guid))
                    .filter_map(|(g, _)| build(g, entries, nested))
                    .collect();
                children.sort_by_key(|n| !matches!(n, SlnNode::Folder { .. }));
                children.extend(files.iter().cloned().map(SlnNode::File));
                SlnNode::Folder { name: name.clone(), children }
            }
        })
    }
    let mut root: Vec<SlnNode> = entries
        .iter()
        .filter(|(g, _)| !nested.contains_key(g))
        .filter_map(|(g, _)| build(g, &entries, &nested))
        .collect();
    root.sort_by_key(|n| !matches!(n, SlnNode::Folder { .. }));
    solution.root = root;
    solution.configurations = configurations;
    Ok(solution)
}

// ---------------------------------------------------------------- projects

fn read_project(path: &Path, display_name: Option<String>) -> Project {
    let dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    let name = display_name
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| path.file_stem().and_then(|s| s.to_str()).unwrap_or("Project").to_string());
    let mut project = Project {
        name,
        path: path.to_path_buf(),
        dir: dir.clone(),
        sdk: String::new(),
        output_type: String::new(),
        is_test: false,
        startable: false,
        profiles: Vec::new(),
        active_profile: None,
    };
    let is_msbuild_project = extension(path).ends_with("proj");
    if let Ok(text) = fs::read_to_string(path) {
        if is_msbuild_project {
            scan_project_xml(&text, &mut project);
        }
    }
    let ext = extension(path);
    let web_or_worker = project.sdk.contains(".Web") || project.sdk.contains(".Worker");
    let exe = matches!(project.output_type.to_ascii_lowercase().as_str(), "exe" | "winexe");
    project.startable = matches!(ext.as_str(), "csproj" | "fsproj" | "vbproj") && (exe || web_or_worker || project.is_test);
    project.profiles = read_run_profiles(&dir.join("Properties").join("launchSettings.json"));
    project.active_profile = read_active_profile(&PathBuf::from(format!("{}.user", path.display())));
    project
}

fn scan_project_xml(text: &str, project: &mut Project) {
    let mut reader = Reader::from_str(text);
    let mut current = Vec::<u8>::new();
    let mut depth = 0usize;
    let mut test_package = false;
    let mut is_test_project = None::<bool>;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                let name = e.name().as_ref().to_vec();
                let attr = |key: &[u8]| -> Option<String> {
                    e.attributes().flatten().find(|a| a.key.as_ref() == key).and_then(|a| a.unescape_value().ok().map(|v| v.to_string()))
                };
                match name.as_slice() {
                    b"Project" if depth == 0 => project.sdk = attr(b"Sdk").unwrap_or_default(),
                    b"Sdk" | b"Import" if project.sdk.is_empty() => {
                        if let Some(sdk) = attr(b"Name").or_else(|| attr(b"Sdk")) {
                            project.sdk = sdk;
                        }
                    }
                    b"PackageReference" => {
                        let include = attr(b"Include").unwrap_or_default().to_ascii_lowercase();
                        if include == "microsoft.net.test.sdk" || include.starts_with("xunit") || include == "mstest" || include == "mstest.testframework" || include == "nunit" {
                            test_package = true;
                        }
                    }
                    _ => {}
                }
                current = name;
                depth += 1;
            }
            Ok(Event::End(_)) => {
                depth = depth.saturating_sub(1);
                current.clear();
            }
            Ok(Event::Text(t)) => {
                let value = t.decode().map(|v| v.trim().to_string()).unwrap_or_default();
                if value.is_empty() {
                    continue;
                }
                match current.as_slice() {
                    b"OutputType" => project.output_type = value,
                    b"IsTestProject" => is_test_project = Some(value.eq_ignore_ascii_case("true")),
                    _ => {}
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    project.is_test = is_test_project.unwrap_or(test_package);
}

fn read_json_lenient(path: &Path) -> Option<Value> {
    let text = fs::read_to_string(path).ok()?;
    let text = text.trim_start_matches('\u{feff}');
    serde_json::from_str(text).ok().or_else(|| {
        // launchSettings.json may contain // comments.
        let stripped: String = text
            .lines()
            .map(|l| if l.trim_start().starts_with("//") { "" } else { l })
            .collect::<Vec<_>>()
            .join("\n");
        serde_json::from_str(&stripped).ok()
    })
}

fn read_run_profiles(path: &Path) -> Vec<RunProfile> {
    let Some(json) = read_json_lenient(path) else { return Vec::new() };
    let Some(profiles) = json.get("profiles").and_then(Value::as_object) else { return Vec::new() };
    profiles
        .iter()
        .filter(|(_, p)| p.get("commandName").and_then(Value::as_str) == Some("Project"))
        .map(|(name, p)| RunProfile {
            name: name.clone(),
            launch_browser: p.get("launchBrowser").and_then(Value::as_bool).unwrap_or(false),
            launch_url: p.get("launchUrl").and_then(Value::as_str).map(str::to_string),
            application_url: p.get("applicationUrl").and_then(Value::as_str).map(str::to_string),
        })
        .collect()
}

fn read_active_profile(user_file: &Path) -> Option<String> {
    let text = fs::read_to_string(user_file).ok()?;
    let start = text.find("<ActiveDebugProfile>")? + "<ActiveDebugProfile>".len();
    let end = text[start..].find("</ActiveDebugProfile>")? + start;
    Some(text[start..end].trim().to_string()).filter(|s| !s.is_empty())
}

fn read_launch_profiles(solution_path: &Path) -> Vec<LaunchProfile> {
    let dir = solution_path.parent().unwrap_or(Path::new("."));
    let stem = solution_path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
    let mut out: Vec<LaunchProfile> = Vec::new();
    let mut seen = HashSet::new();
    for file in [format!("{stem}.slnLaunch"), format!("{stem}.slnLaunch.user")] {
        let Some(Value::Array(items)) = read_json_lenient(&dir.join(file)) else { continue };
        for item in items {
            let Some(name) = item.get("Name").and_then(Value::as_str) else { continue };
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

// ---------------------------------------------------------------- tests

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
