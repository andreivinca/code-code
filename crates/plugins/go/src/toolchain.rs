//! The Go toolchain and the tools installed with it: `go` itself, found where the
//! Go installers put it, and gopls and Delve, which `go install` builds, on first
//! use, into code-code's folder of the user's local app data.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context as _, anyhow};
use code_code_core::install::tool_dir;
use code_code_core::paths::find_on_path;
use code_code_core::process;

/// The gopls release to install.
const GOPLS_VERSION: &str = "v0.24.0";

/// The Delve release to install.
const DELVE_VERSION: &str = "v1.27.2";

/// What programs end with here.
pub const EXE: &str = std::env::consts::EXE_SUFFIX;

/// Two installs of the same tool at once must not build it twice.
static INSTALLING: Mutex<()> = Mutex::new(());

/// A tool `go install` builds.
struct GoTool {
    /// The program's name, without `.exe`.
    name: &'static str,
    /// What `go install` takes, without the version.
    package: &'static str,
    version: &'static str,
}

const GOPLS: GoTool = GoTool { name: "gopls", package: "golang.org/x/tools/gopls", version: GOPLS_VERSION };
const DELVE: GoTool = GoTool { name: "dlv", package: "github.com/go-delve/delve/cmd/dlv", version: DELVE_VERSION };

/// `go`: on the `PATH`, or where the official installers and Linux packages put it.
pub fn find_go() -> Option<PathBuf> {
    let program = format!("go{EXE}");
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

/// The gopls language server, when it has been installed.
pub fn find_gopls() -> Option<PathBuf> {
    find(&GOPLS)
}

/// The gopls language server, installed first when it is not there. Blocks while
/// `go install` builds it, so call it off the UI thread.
pub fn ensure_gopls() -> anyhow::Result<PathBuf> {
    ensure(&GOPLS, "the Go language server (gopls)")
}

/// The Delve debugger, when it has been installed.
pub fn find_delve() -> Option<PathBuf> {
    find(&DELVE)
}

/// The Delve debugger, installed first when it is not there. Blocks while `go
/// install` builds it, so call it off the UI thread.
pub fn ensure_delve() -> anyhow::Result<PathBuf> {
    ensure(&DELVE, "the Go debugger (Delve)")
}

/// `tool` as code-code installed it, else one on the `PATH`.
fn find(tool: &GoTool) -> Option<PathBuf> {
    let program = format!("{}{EXE}", tool.name);
    install_dir(tool).map(|dir| dir.join(&program)).filter(|path| path.is_file()).or_else(|| find_on_path(&program))
}

/// `tool`, built with `go install` when it is missing. It is built beside its folder,
/// which takes its place at the end, so an interrupted install never leaves half a tool.
fn ensure(tool: &GoTool, what: &str) -> anyhow::Result<PathBuf> {
    let _installing = INSTALLING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(program) = find(tool) {
        return Ok(program);
    }
    let go = find_go().ok_or_else(|| anyhow!("Installing {what} needs Go, and there is no `go` on the PATH"))?;
    let dir = install_dir(tool).ok_or_else(|| anyhow!("There is no local app data folder to install {what} to"))?;
    let partial = dir.with_file_name(format!("{}-{}.partial", tool.name, tool.version));
    let _ = std::fs::remove_dir_all(&partial);
    std::fs::create_dir_all(&partial).with_context(|| format!("Could not create {}", partial.display()))?;
    let mut command = process::command(&go);
    command.args(["install", &format!("{}@{}", tool.package, tool.version)]).env("GOBIN", &partial);
    process::output_of(command).with_context(|| format!("Could not install {what}"))?;
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::rename(&partial, &dir).with_context(|| format!("Could not move {what} to {}", dir.display()))?;
    find(tool).ok_or_else(|| anyhow!("`go install` built no {} in {}", tool.name, dir.display()))
}

/// A folder per version, so a newer code-code installs its own.
fn install_dir(tool: &GoTool) -> Option<PathBuf> {
    tool_dir(&format!("{}-{}", tool.name, tool.version))
}

/// The `languageId` of a file gopls reads.
pub fn language_id(path: &Path) -> Option<&'static str> {
    match path.file_name().and_then(|name| name.to_str()) {
        Some("go.mod") => Some("go.mod"),
        Some("go.work") => Some("go.work"),
        Some(name) if name.ends_with(".go") => Some("go"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_files_gopls_reads() {
        assert_eq!(language_id(Path::new("cmd/api/main.go")), Some("go"));
        assert_eq!(language_id(Path::new("go.mod")), Some("go.mod"));
        assert_eq!(language_id(Path::new("README.md")), None);
    }
}
