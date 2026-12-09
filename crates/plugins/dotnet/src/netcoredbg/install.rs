//! Downloading netcoredbg on first use, into code-code's folder of the user's
//! local app data. Uses the `curl` and `tar` every supported system has (on
//! Windows, the ones in System32; their `tar` also unpacks `.zip`).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

use anyhow::{Context as _, anyhow, bail, ensure};

use super::PROGRAM;

/// The netcoredbg release to download; the release packages ship the same one.
const VERSION: &str = "3.2.0-1092";

/// Apps that start together must not download it twice at once.
static INSTALLING: Mutex<()> = Mutex::new(());

/// Where a downloaded netcoredbg is, whether or not it is there yet.
pub(super) fn installed_program() -> Option<PathBuf> {
    Some(install_dir()?.join("netcoredbg").join(PROGRAM))
}

/// Download and unpack netcoredbg, unless that is done already. Takes a while
/// the first time, so call it off the UI thread.
pub(super) fn install() -> anyhow::Result<PathBuf> {
    let _installing = INSTALLING.lock().unwrap_or_else(|e| e.into_inner());
    let dir = install_dir().ok_or_else(|| anyhow!("There is no local app data folder to download netcoredbg to"))?;
    let program = dir.join("netcoredbg").join(PROGRAM);
    if program.is_file() {
        return Ok(program);
    }
    let asset = asset().ok_or_else(|| anyhow!("netcoredbg has no build for {} on {}", std::env::consts::OS, std::env::consts::ARCH))?;
    // Unpack beside the final folder and move it in place at the end, so an
    // interrupted download never leaves a half-installed debugger.
    let partial = dir.with_file_name(format!("netcoredbg-{VERSION}.partial"));
    let _ = std::fs::remove_dir_all(&partial);
    std::fs::create_dir_all(&partial).with_context(|| format!("Could not create {}", partial.display()))?;
    let archive = partial.join(asset);
    let url = format!("https://github.com/Samsung/netcoredbg/releases/download/{VERSION}/{asset}");
    run(system_tool("curl"), &["-fsSL", "--retry", "2", "-o", &archive.to_string_lossy(), &url]).context("Could not download netcoredbg")?;
    run(system_tool("tar"), &["-xf", &archive.to_string_lossy(), "-C", &partial.to_string_lossy()]).context("Could not unpack netcoredbg")?;
    std::fs::remove_file(&archive)?;
    // What is left of an earlier install that lost its program.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::rename(&partial, &dir).with_context(|| format!("Could not move netcoredbg to {}", dir.display()))?;
    ensure!(program.is_file(), "The netcoredbg download has no {}", program.display());
    Ok(program)
}

/// A folder per version, so a newer code-code downloads its own.
fn install_dir() -> Option<PathBuf> {
    Some(dirs::data_local_dir()?.join("code-code").join(format!("netcoredbg-{VERSION}")))
}

/// The release file for this system.
fn asset() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("netcoredbg-win64.zip"),
        ("linux", "x86_64") => Some("netcoredbg-linux-amd64.tar.gz"),
        ("linux", "aarch64") => Some("netcoredbg-linux-arm64.tar.gz"),
        ("macos", "aarch64") => Some("netcoredbg-osx-arm64.zip"),
        _ => None,
    }
}

/// On Windows the System32 copy, not whatever else is on the `PATH` (Git's `tar`
/// cannot unpack a `.zip`).
fn system_tool(name: &str) -> PathBuf {
    match std::env::var_os("SystemRoot").filter(|_| cfg!(windows)) {
        Some(root) => Path::new(&root).join("System32").join(format!("{name}.exe")),
        None => PathBuf::from(name),
    }
}

fn run(program: PathBuf, args: &[&str]) -> anyhow::Result<()> {
    let mut command = Command::new(&program);
    command.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(code_code_core::process::CREATE_NO_WINDOW);
    }
    let output = command.output().with_context(|| format!("Could not run {}", program.display()))?;
    if !output.status.success() {
        bail!("{} failed: {}", program.display(), String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(())
}
