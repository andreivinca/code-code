//! The Rust toolchain: `cargo` and `rustup`, found on the `PATH` or in Cargo's
//! home (`~/.cargo/bin`, where rustup puts them but a desktop session may not
//! look), and rust-analyzer, which rustup installs as a component of the toolchain.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context as _, anyhow};
use code_code_core::paths::find_on_path;
use code_code_core::process;

/// What programs end with here.
pub const EXE: &str = std::env::consts::EXE_SUFFIX;

/// The start-up check and a document opening at the same time must not install it twice.
static INSTALLING: Mutex<()> = Mutex::new(());

/// `cargo`, or why there is none.
pub fn require_cargo() -> anyhow::Result<PathBuf> {
    find_cargo().ok_or_else(|| anyhow!("Rust is not installed: there is no `cargo` on the PATH or in ~/.cargo/bin (get it from https://rustup.rs)"))
}

pub fn find_cargo() -> Option<PathBuf> {
    find_tool("cargo")
}

/// rust-analyzer, when the toolchain has it: rustup's component, or else one on the `PATH`.
pub fn find_rust_analyzer() -> Option<PathBuf> {
    match find_tool("rustup") {
        Some(rustup) => {
            let mut command = process::command(&rustup);
            command.args(["which", "rust-analyzer"]);
            let path = PathBuf::from(process::output_of(command).ok()?.trim());
            path.is_file().then_some(path)
        }
        None => find_on_path(&format!("rust-analyzer{EXE}")),
    }
}

/// rust-analyzer, added to the toolchain with rustup first when it is not there.
/// Blocks while rustup downloads it, so call it off the UI thread.
pub fn ensure_rust_analyzer() -> anyhow::Result<PathBuf> {
    let _installing = INSTALLING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(program) = find_rust_analyzer() {
        return Ok(program);
    }
    let rustup = find_tool("rustup").ok_or_else(|| anyhow!("rust-analyzer is not installed, and there is no rustup to add it with"))?;
    let mut command = process::command(&rustup);
    command.args(["component", "add", "rust-analyzer"]);
    process::output_of(command).context("Could not add rust-analyzer to the Rust toolchain")?;
    find_rust_analyzer().ok_or_else(|| anyhow!("rustup added rust-analyzer, but `rustup which rust-analyzer` does not find it"))
}

/// The `languageId` of a file rust-analyzer reads.
pub fn language_id(path: &Path) -> Option<&'static str> {
    (code_code_core::paths::extension(path) == "rs").then_some("rust")
}

/// `name` on the `PATH`, else in Cargo's home.
fn find_tool(name: &str) -> Option<PathBuf> {
    let program = format!("{name}{EXE}");
    find_on_path(&program).or_else(|| cargo_home().map(|home| home.join("bin").join(&program)).filter(|path| path.is_file()))
}

/// `CARGO_HOME`, else `~/.cargo`.
fn cargo_home() -> Option<PathBuf> {
    std::env::var_os("CARGO_HOME").map(PathBuf::from).or_else(|| dirs::home_dir().map(|home| home.join(".cargo")))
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
