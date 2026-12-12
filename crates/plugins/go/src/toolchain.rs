//! The Go toolchain and the tools installed with it: `go` itself, found where the
//! Go installers put it, and gopls and Delve, which `go install` builds, on first
//! use, into code-code's folder of the user's local app data.

use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::{Context as _, anyhow};
use code_code_core::install::{find_or_install, install_into, versioned_dir};
use code_code_core::paths::{find_on_path, program_name};
use code_code_core::process;

/// Two installs of the same tool at once must not build it twice.
static INSTALLING: Mutex<()> = Mutex::new(());

/// A tool `go install` builds.
pub struct GoTool {
    /// The program's name, without `.exe`.
    pub name: &'static str,
    /// What `go install` takes, without the version.
    pub package: &'static str,
    /// The release to install, as `go install` names it (`v1.2.3`).
    pub version: &'static str,
}

/// `go`: on the `PATH`, or where the official installers and Linux packages put it.
pub fn find_go() -> Option<PathBuf> {
    let program = program_name("go");
    if let Some(go) = find_on_path(&program) {
        return Some(go);
    }
    let goroot = std::env::var_os("GOROOT").map(PathBuf::from);
    let installed = if cfg!(windows) {
        vec![PathBuf::from(r"C:\Program Files\Go")]
    } else {
        vec![PathBuf::from("/usr/local/go"), PathBuf::from("/usr/lib/go"), PathBuf::from("/opt/homebrew/opt/go/libexec")]
    };
    goroot.into_iter().chain(installed).map(|root| root.join("bin").join(&program)).find(|go| go.is_file())
}

/// `go`, or why there is none.
pub fn require_go() -> anyhow::Result<PathBuf> {
    find_go().ok_or_else(|| anyhow!("Go is not installed: there is no `go` on the PATH (get it from https://go.dev/dl)"))
}

/// `tool` as code-code installed it, else one on the `PATH`.
pub fn find(tool: &GoTool) -> Option<PathBuf> {
    let program = program_name(tool.name);
    install_dir(tool).map(|dir| dir.join(&program)).filter(|path| path.is_file()).or_else(|| find_on_path(&program))
}

/// `tool`, built with `go install` when it is missing. It is built beside its folder,
/// which takes its place at the end, so an interrupted install never leaves half a tool.
pub fn ensure(tool: &GoTool, what: &str) -> anyhow::Result<PathBuf> {
    find_or_install(&INSTALLING, || find(tool), || install(tool, what))
}

/// Build `tool` with `go install` into its folder.
fn install(tool: &GoTool, what: &str) -> anyhow::Result<PathBuf> {
    let go = find_go().ok_or_else(|| anyhow!("Installing {what} needs Go, and there is no `go` on the PATH"))?;
    let dir = install_dir(tool).ok_or_else(|| anyhow!("There is no local app data folder to install {what} to"))?;
    install_into(&dir, what, |partial| {
        let mut command = process::command(&go);
        command.args(["install", &format!("{}@{}", tool.package, tool.version)]).env("GOBIN", partial);
        process::output_of(command).with_context(|| format!("Could not install {what}"))?;
        Ok(())
    })?;
    find(tool).ok_or_else(|| anyhow!("`go install` built no {} in {}", tool.name, dir.display()))
}

/// A folder per version, so a newer code-code installs its own.
fn install_dir(tool: &GoTool) -> Option<PathBuf> {
    versioned_dir(tool.name, tool.version)
}
