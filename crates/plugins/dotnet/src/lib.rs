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
mod toolchain;

use std::path::Path;

use code_code_core::plugin::{icons, InstallStep, ProjectModel, ProjectPlugin, ToolInstall};
use serde_json::Value;

pub use model::DotNetProject;
use solution::SolutionFile;

pub struct DotNetPlugin;

impl ProjectPlugin for DotNetPlugin {
    fn kind(&self) -> &'static str {
        "dotnet"
    }

    fn open_label(&self) -> Option<&'static str> {
        Some("Open Solution...")
    }

    /// A solution or project file; a folder opens as a folder.
    fn claims(&self, path: &Path) -> bool {
        path.is_file() && SolutionFile::of(path).is_some()
    }

    fn open(&self, path: &Path) -> anyhow::Result<Box<dyn ProjectModel>> {
        Ok(Box::new(DotNetProject::open(path)?))
    }

    fn icon(&self) -> &'static str {
        icons::DOTNET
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
