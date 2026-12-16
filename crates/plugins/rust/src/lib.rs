//! The Rust plugin of code-code: opens a folder with a `Cargo.toml` as a Cargo
//! package or workspace, builds and starts its binaries and examples with
//! `cargo build`, debugs them with CodeLLDB and gives Rust code intelligence
//! through rust-analyzer.

mod cargo;
mod codelldb;
mod diagnostics;
mod model;
mod rust_analyzer;
mod toolchain;

use std::path::Path;

use code_code_core::plugin::{icons, InstallStep, ProjectModel, ProjectPlugin, ToolInstall};

pub use model::RustProject;

pub struct RustPlugin;

impl ProjectPlugin for RustPlugin {
    fn kind(&self) -> &'static str {
        "rust"
    }

    /// Packages open as folders, with Open Folder.
    fn open_label(&self) -> Option<&'static str> {
        None
    }

    /// A folder with a `Cargo.toml`.
    fn claims(&self, path: &Path) -> bool {
        path.is_dir() && path.join("Cargo.toml").is_file()
    }

    fn open(&self, path: &Path) -> anyhow::Result<Box<dyn ProjectModel>> {
        Ok(Box::new(RustProject::open(path)?))
    }

    fn icon(&self) -> &'static str {
        icons::RUST
    }

    /// CodeLLDB to debug, and rust-analyzer for code intelligence; without Cargo
    /// there is no toolchain to add rust-analyzer to.
    fn missing_tools(&self) -> Option<ToolInstall> {
        let steps = vec![
            InstallStep { missing: codelldb::find_codelldb().is_none(), ensure: codelldb::ensure_codelldb },
            InstallStep { missing: toolchain::find_cargo().is_some() && rust_analyzer::find_rust_analyzer().is_none(), ensure: rust_analyzer::ensure_rust_analyzer },
        ];
        ToolInstall::of("Rust", "debugger, rust-analyzer", steps)
    }
}
