//! The TypeScript language server: TypeScript 7's native compiler started with
//! `--lsp`, which also reads JavaScript. Installed with npm, on first use, into
//! code-code's folder of the user's local app data.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context as _, anyhow};
use code_code_core::install::{find_or_install, install_into, run_quietly, versioned_dir};
use code_code_core::paths::{extension, program_name};

use crate::toolchain;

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
    find_or_install(&INSTALLING, find_typescript, install)
}

/// Install the compiler with npm into its folder.
fn install() -> anyhow::Result<PathBuf> {
    let dir = install_dir().ok_or_else(|| anyhow!("There is no local app data folder to install TypeScript to"))?;
    let npm = toolchain::find_npm().ok_or_else(|| anyhow!("Installing the TypeScript language server needs npm, and it is not on the PATH"))?;
    // npm installs beside the final folder, which takes its place at the end, so an
    // interrupted install never leaves half a compiler.
    install_into(&dir, "TypeScript", |partial| {
        let prefix = partial.to_string_lossy();
        run_quietly(&npm, &["install", "--prefix", &prefix, "--no-audit", "--no-fund", &format!("typescript@{VERSION}")])
            .context("Could not install the TypeScript language server")
    })?;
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
    let name = program_name("tsc");
    let packages = std::fs::read_dir(dir.join("node_modules").join("@typescript")).ok()?;
    packages.flatten().map(|package| package.path().join("lib").join(&name)).find(|program| program.is_file())
}

/// A folder per version, so a newer code-code installs its own.
fn install_dir() -> Option<PathBuf> {
    versioned_dir("typescript", VERSION)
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
