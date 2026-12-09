//! Project files: what kind of project it is, its `launchSettings.json` run
//! profiles and the profile Visual Studio last used.

use std::fs;
use std::path::{Path, PathBuf};

use quick_xml::Reader;
use quick_xml::events::Event;
use serde_json::Value;
use code_code_core::paths::extension;

use super::parse::{attribute, read_json_lenient};
use super::solution::{Project, RunProfile};

pub(super) fn read_project(path: &Path, display_name: Option<String>) -> Project {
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
                let attr = |key: &[u8]| attribute(&e, key);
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
            environment: p
                .get("environmentVariables")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_string())))
                .collect(),
            command_line_args: p.get("commandLineArgs").and_then(Value::as_str).map(str::to_string),
        })
        .collect()
}

fn read_active_profile(user_file: &Path) -> Option<String> {
    let text = fs::read_to_string(user_file).ok()?;
    let start = text.find("<ActiveDebugProfile>")? + "<ActiveDebugProfile>".len();
    let end = text[start..].find("</ActiveDebugProfile>")? + start;
    Some(text[start..end].trim().to_string()).filter(|s| !s.is_empty())
}
