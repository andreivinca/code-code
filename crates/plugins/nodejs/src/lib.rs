//! The Node.js plugin of code-code: opens a folder with a `package.json` as a
//! package, runs its scripts with its package manager (npm, pnpm, yarn or bun),
//! debugs them with js-debug and gives TypeScript and JavaScript code
//! intelligence through TypeScript's language server.

mod diagnostics;
mod js_debug;
mod model;
mod package;
mod toolchain;
mod typescript;

use std::path::Path;

use code_code_core::plugin::{icons, InstallStep, ProjectModel, ProjectPlugin, ToolInstall};

pub use model::NodeProject;

pub struct NodePlugin;

impl ProjectPlugin for NodePlugin {
    fn kind(&self) -> &'static str {
        "nodejs"
    }

    /// Packages open as folders, with Open Folder.
    fn open_label(&self) -> Option<&'static str> {
        None
    }

    /// A folder with a `package.json`.
    fn claims(&self, path: &Path) -> bool {
        path.is_dir() && path.join("package.json").is_file()
    }

    fn open(&self, path: &Path) -> anyhow::Result<Box<dyn ProjectModel>> {
        Ok(Box::new(NodeProject::open(path)?))
    }

    fn icon(&self) -> &'static str {
        icons::NODEJS
    }

    /// js-debug to debug, and TypeScript for code intelligence.
    fn missing_tools(&self) -> Option<ToolInstall> {
        let steps = vec![
            InstallStep { missing: js_debug::find_js_debug().is_none(), ensure: js_debug::ensure_js_debug },
            InstallStep { missing: typescript::find_typescript().is_none(), ensure: typescript::ensure_typescript },
        ];
        ToolInstall::of("Node.js", "debugger, TypeScript language server", steps)
    }
}
