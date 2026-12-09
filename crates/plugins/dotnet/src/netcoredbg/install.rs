//! Downloading netcoredbg on first use, into code-code's folder of the user's
//! local app data.

use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::{anyhow, ensure};
use code_code_core::install::{download_and_unpack, tool_dir};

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
    let url = format!("https://github.com/Samsung/netcoredbg/releases/download/{VERSION}/{asset}");
    download_and_unpack(&url, &dir, "netcoredbg")?;
    ensure!(program.is_file(), "The netcoredbg download has no {}", program.display());
    Ok(program)
}

/// A folder per version, so a newer code-code downloads its own.
fn install_dir() -> Option<PathBuf> {
    tool_dir(&format!("netcoredbg-{VERSION}"))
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
