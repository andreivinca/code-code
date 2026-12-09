//! The .NET plugin of code-code: opens `.sln`, `.slnx` and project files as
//! solutions, builds and runs them with the `dotnet` CLI, debugs them with
//! netcoredbg, and gives C# code intelligence through Roslyn's language server.

mod explorer;
mod model;
mod netcoredbg;
mod roslyn;
pub mod solution;
mod startup;

use std::path::Path;

use code_code_core::paths::extension;
use code_code_core::plugin::{ProjectModel, ProjectPlugin, ToolInstall};
use serde_json::{Value, json};

pub use model::DotNetProject;

/// The .NET logo from Simple Icons (CC0).
const ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M24 8.77h-2.468v7.565h-1.425V8.77h-2.462V7.53H24zm-6.852 7.565h-4.821V7.53h4.63v1.24h-3.205v2.494h2.953v1.234h-2.953v2.604h3.396zm-6.708 0H8.882L4.78 9.863a2.896 2.896 0 0 1-.258-.51h-.036c.032.189.048.592.048 1.21v5.772H3.157V7.53h1.659l3.965 6.32c.167.261.275.442.323.54h.024c-.04-.233-.06-.629-.06-1.185V7.529h1.372zm-8.703-.693a.868.829 0 0 1-.869.829.868.829 0 0 1-.868-.83.868.829 0 0 1 .868-.828.868.829 0 0 1 .869.829Z"/></svg>"##;

/// The agent tool that writes a startup profile to the solution's `.slnLaunch` file.
pub const CREATE_STARTUP_CONFIGURATION: &str = "create_startup_configuration";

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
        let ext = extension(path);
        path.is_file() && (ext == "sln" || ext == "slnx" || ext.ends_with("proj"))
    }

    fn open(&self, path: &Path) -> anyhow::Result<Box<dyn ProjectModel>> {
        Ok(Box::new(DotNetProject::open(path)?))
    }

    fn icon(&self) -> &'static str {
        ICON
    }

    /// netcoredbg to debug, and the Roslyn language server for C# code intelligence.
    fn missing_tools(&self) -> Option<ToolInstall> {
        let debugger_missing = netcoredbg::find_netcoredbg().is_none();
        let roslyn_missing = roslyn::find_roslyn().is_none();
        if !debugger_missing && !roslyn_missing {
            return None;
        }
        let install = move || {
            let mut errors = Vec::new();
            if debugger_missing {
                if let Err(error) = netcoredbg::ensure_netcoredbg() {
                    errors.push(format!("{error:#}"));
                }
            }
            if roslyn_missing {
                if let Err(error) = roslyn::ensure_roslyn() {
                    errors.push(format!("{error:#}"));
                }
            }
            errors
        };
        Some(ToolInstall {
            status: "Installing the .NET tools (debugger, C# language server), only this once...".into(),
            done: "The .NET tools are installed".into(),
            install: Box::new(install),
        })
    }

    fn agent_tools(&self) -> Vec<Value> {
        vec![json!({
            "name": CREATE_STARTUP_CONFIGURATION,
            "title": "Create startup configuration",
            "description": "Create a named startup profile for one or more runnable projects of a .NET solution. Saves it in the solution's .slnLaunch file and makes it available in the toolbar immediately. Selects it by default but does not start any apps. Existing profiles are preserved; duplicate names or projects, ambiguous project names and non-startable projects are rejected. Use start to run it; Debug/Release are existing build configurations selected separately.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "minLength": 1, "description": "New startup profile name." },
                    "startup_projects": { "type": "array", "minItems": 1, "uniqueItems": true, "items": { "type": "string", "minLength": 1 }, "description": "Runnable project names or project file paths (absolute or relative to the solution), from get_status run.details.project_details." },
                    "select": { "type": "boolean", "default": true, "description": "Select this profile as the current startup without running it." },
                },
                "required": ["name", "startup_projects"],
            },
            "annotations": { "destructiveHint": false, "idempotentHint": false, "openWorldHint": false },
        })]
    }
}
