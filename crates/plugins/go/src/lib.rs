//! The Go plugin of code-code: opens a folder with a `go.mod` (or `go.work`) as a
//! module, builds and starts its main packages with `go build`, debugs them with
//! Delve and gives Go code intelligence through gopls.

mod delve;
mod diagnostics;
mod gopls;
mod model;
mod packages;
mod toolchain;

use std::path::Path;

use code_code_core::plugin::view::PluginFuture;
use code_code_core::plugin::{InstallStep, ProjectModel, ProjectPlugin, ThreadChoices, ToolInstall, thread_workspace};

pub use model::GoProject;

/// The icon of its projects: the Go logo from Simple Icons (CC0).
const ICON: &str = include_str!("icon.svg");

pub struct GoPlugin;

impl ProjectPlugin for GoPlugin {
    fn kind(&self) -> &'static str {
        "go"
    }

    /// Modules open as folders, with Open Folder.
    fn open_label(&self) -> Option<&'static str> {
        None
    }

    /// A folder with a `go.mod` or a `go.work`.
    fn claims(&self, path: &Path) -> bool {
        path.is_dir() && (path.join("go.mod").is_file() || path.join("go.work").is_file())
    }

    fn markers(&self) -> &'static [code_code_core::plugin::Marker] {
        use code_code_core::plugin::Marker::Name;
        &[Name("go.mod"), Name("go.work")]
    }

    fn open(&self, path: &Path) -> anyhow::Result<Box<dyn ProjectModel>> {
        Ok(Box::new(GoProject::open(path)?))
    }

    fn icon(&self) -> &'static str {
        ICON
    }

    /// The original checkout, and a new worktree of it in a Git repository.
    fn thread_choices(&self, path: &Path) -> PluginFuture<ThreadChoices> {
        thread_workspace::checkout_choices(path)
    }

    fn color(&self) -> Option<u32> {
        Some(0x79c6e6)
    }

    /// Delve to debug and gopls for code intelligence, which `go install` builds;
    /// without Go there is nothing to install them with.
    fn missing_tools(&self) -> Option<ToolInstall> {
        let steps = vec![
            InstallStep { missing: delve::find_delve().is_none(), ensure: delve::ensure_delve },
            InstallStep { missing: gopls::find_gopls().is_none(), ensure: gopls::ensure_gopls },
        ];
        ToolInstall::of("Go", "debugger, language server", steps).filter(|_| toolchain::find_go().is_some())
    }
}
