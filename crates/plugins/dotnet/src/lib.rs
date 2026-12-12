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

use code_code_core::plugin::{InstallStep, ProjectModel, ProjectPlugin, ToolInstall};
use serde_json::Value;

pub use model::DotNetProject;
use solution::SolutionFile;

/// The .NET logo from Simple Icons (CC0).
const ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M24 8.77h-2.468v7.565h-1.425V8.77h-2.462V7.53H24zm-6.852 7.565h-4.821V7.53h4.63v1.24h-3.205v2.494h2.953v1.234h-2.953v2.604h3.396zm-6.708 0H8.882L4.78 9.863a2.896 2.896 0 0 1-.258-.51h-.036c.032.189.048.592.048 1.21v5.772H3.157V7.53h1.659l3.965 6.32c.167.261.275.442.323.54h.024c-.04-.233-.06-.629-.06-1.185V7.529h1.372zm-8.703-.693a.868.829 0 0 1-.869.829.868.829 0 0 1-.868-.83.868.829 0 0 1 .868-.828.868.829 0 0 1 .869.829Z"/></svg>"##;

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
