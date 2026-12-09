//! The TypeScript language server: TypeScript 7's native compiler started with
//! `--lsp`, which also reads JavaScript. Installed with npm, on first use, into
//! code-code's folder of the user's local app data.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context as _, anyhow};
use code_code_core::install::{run_quietly, tool_dir};
use code_code_core::paths::{extension, find_on_path};

use crate::package::PackageManager;

/// The TypeScript release to install.
const VERSION: &str = "7.0.2";

/// The start-up check and a document opening at the same time must not install it twice.
static INSTALLING: Mutex<()> = Mutex::new(());

/// The compiler, when it has been installed.
pub fn find_typescript() -> Option<PathBuf> {
    program_in(&install_dir()?)
}

/// The compiler, installed first when it is not there. Blocks while npm installs
/// it, so call it off the UI thread.
pub fn ensure_typescript() -> anyhow::Result<PathBuf> {
    let _installing = INSTALLING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(program) = find_typescript() {
        return Ok(program);
    }
    let dir = install_dir().ok_or_else(|| anyhow!("There is no local app data folder to install TypeScript to"))?;
    let npm = find_on_path(&PackageManager::Npm.program()).ok_or_else(|| anyhow!("Installing the TypeScript language server needs npm, and it is not on the PATH"))?;
    // npm installs beside the final folder, which takes its place at the end, so an
    // interrupted install never leaves half a compiler.
    let partial = dir.with_file_name(format!("typescript-{VERSION}.partial"));
    let _ = std::fs::remove_dir_all(&partial);
    std::fs::create_dir_all(&partial).with_context(|| format!("Could not create {}", partial.display()))?;
    let prefix = partial.to_string_lossy();
    run_quietly(&npm, &["install", "--prefix", &prefix, "--no-audit", "--no-fund", &format!("typescript@{VERSION}")])
        .context("Could not install the TypeScript language server")?;
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::rename(&partial, &dir).with_context(|| format!("Could not move TypeScript to {}", dir.display()))?;
    program_in(&dir).ok_or_else(|| anyhow!("The TypeScript install in {} has no native compiler for this system", dir.display()))
}

/// The `languageId` of a file the server reads.
pub fn language_id(path: &Path) -> Option<&'static str> {
    match extension(path).as_str() {
        "ts" | "mts" | "cts" => Some("typescript"),
        "tsx" => Some("typescriptreact"),
        "js" | "mjs" | "cjs" => Some("javascript"),
        "jsx" => Some("javascriptreact"),
        _ => None,
    }
}

/// The native compiler npm put in the platform package
/// (`node_modules/@typescript/typescript-linux-x64/lib/tsc`).
fn program_in(dir: &Path) -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "tsc.exe"
    } else {
        "tsc"
    };
    let packages = std::fs::read_dir(dir.join("node_modules").join("@typescript")).ok()?;
    packages.flatten().map(|package| package.path().join("lib").join(name)).find(|program| program.is_file())
}

/// A folder per version, so a newer code-code installs its own.
fn install_dir() -> Option<PathBuf> {
    tool_dir(&format!("typescript-{VERSION}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_languages_it_reads() {
        assert_eq!(language_id(Path::new("src/App.tsx")), Some("typescriptreact"));
        assert_eq!(language_id(Path::new("index.mjs")), Some("javascript"));
        assert_eq!(language_id(Path::new("Button.jsx")), Some("javascriptreact"));
        assert_eq!(language_id(Path::new("styles.css")), None);
    }
}
