//! The .NET plugin of code-code: opens `.sln`, `.slnx` and project files as
//! solutions, builds and runs them with the `dotnet` CLI, debugs them with
//! netcoredbg, and gives C# code intelligence through Roslyn's language server.

mod agent_tools;
mod diagnostics;
mod explorer;
mod model;
mod netcoredbg;
mod roslyn;
pub mod solution;
mod startup;
mod test_output;
mod toolchain;

use std::path::Path;

use code_code_core::plugin::{InstallStep, ProjectModel, ProjectPlugin, ToolInstall};
use serde_json::Value;

use model::DotNetProject;
use solution::SolutionFile;

/// The icon of its projects: a solution's projects, stacked.
const ICON: &str = include_str!("icon.svg");

pub struct DotNetPlugin;

impl ProjectPlugin for DotNetPlugin {
    fn kind(&self) -> &'static str {
        "dotnet"
    }

    fn open_label(&self) -> Option<&'static str> {
        Some("Open .net Solution...")
    }

    /// A solution or project file; a folder opens as a folder.
    fn claims(&self, path: &Path) -> bool {
        path.is_file() && SolutionFile::of(path).is_some()
    }

    fn markers(&self) -> &'static [code_code_core::plugin::Marker] {
        use code_code_core::plugin::Marker::Extension;
        &[Extension("sln"), Extension("slnx"), Extension("csproj"), Extension("fsproj"), Extension("vbproj")]
    }

    fn open(&self, path: &Path) -> anyhow::Result<Box<dyn ProjectModel>> {
        Ok(Box::new(DotNetProject::open(path)?))
    }

    fn icon(&self) -> &'static str {
        ICON
    }

    /// netcoredbg to debug, and the Roslyn language server for C# code intelligence.
    fn missing_tools(&self) -> Option<ToolInstall> {
        let steps = vec![
            InstallStep { missing: netcoredbg::find_netcoredbg().is_none(), ensure: netcoredbg::ensure_netcoredbg },
            InstallStep { missing: roslyn::find_roslyn().is_none(), ensure: roslyn::ensure_roslyn },
        ];
        ToolInstall::of(".NET", "debugger, C# language server", steps)
    }

    fn agent_tools(&self) -> Vec<Value> {
        agent_tools::list()
    }
}
