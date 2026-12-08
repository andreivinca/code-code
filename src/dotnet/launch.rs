//! `.slnLaunch` files: Visual Studio's multi-project launch profiles.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::parse::{read_json_lenient, resolve};
use super::solution::LaunchProfile;

pub(super) fn read_launch_profiles(solution_path: &Path) -> Vec<LaunchProfile> {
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
