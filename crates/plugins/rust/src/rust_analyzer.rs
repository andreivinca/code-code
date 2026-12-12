//! The Rust language server: rust-analyzer, which rustup installs as a component
//! of the toolchain.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context as _, anyhow};
use code_code_core::install::find_or_install;
use code_code_core::paths::find_program;
use code_code_core::process;

use crate::toolchain;

/// The start-up check and a document opening at the same time must not install it twice.
static INSTALLING: Mutex<()> = Mutex::new(());

/// rust-analyzer, when the toolchain has it: rustup's component, or else one on the `PATH`.
pub fn find_rust_analyzer() -> Option<PathBuf> {
    match toolchain::find_rustup() {
        Some(rustup) => {
            let mut command = process::command(&rustup);
            command.args(["which", "rust-analyzer"]);
            let path = PathBuf::from(process::output_of(command).ok()?.trim());
            path.is_file().then_some(path)
        }
        None => find_program("rust-analyzer"),
    }
}

/// rust-analyzer, added to the toolchain with rustup first when it is not there.
/// Blocks while rustup downloads it, so call it off the UI thread.
pub fn ensure_rust_analyzer() -> anyhow::Result<PathBuf> {
    find_or_install(&INSTALLING, find_rust_analyzer, install)
}

/// Add rust-analyzer to the toolchain with rustup.
fn install() -> anyhow::Result<PathBuf> {
    let rustup = toolchain::find_rustup().ok_or_else(|| anyhow!("rust-analyzer is not installed, and there is no rustup to add it with"))?;
    let mut command = process::command(&rustup);
    command.args(["component", "add", "rust-analyzer"]);
    process::output_of(command).context("Could not add rust-analyzer to the Rust toolchain")?;
    find_rust_analyzer().ok_or_else(|| anyhow!("rustup added rust-analyzer, but `rustup which rust-analyzer` does not find it"))
}

/// The `languageId` of a file rust-analyzer reads.
pub fn language_id(path: &Path) -> Option<&'static str> {
    (code_code_core::paths::extension(path) == "rs").then_some("rust")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_files_rust_analyzer_reads() {
        assert_eq!(language_id(Path::new("src/main.rs")), Some("rust"));
        assert_eq!(language_id(Path::new("Cargo.toml")), None);
    }
}
