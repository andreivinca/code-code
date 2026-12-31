//! Whether a newer code-code has been released: the latest GitHub release of the
//! repository, asked for with the same `curl` that downloads the plugins' tools. On
//! Windows the release's installer installs it: downloaded from the release, checked
//! against the digest GitHub keeps of it, then run with `msiexec`.

use std::io::Read as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, anyhow, ensure};
use serde::Deserialize;
use sha2::{Digest as _, Sha256};

use crate::hex::hex;
use crate::install::{run_quietly, system_tool};
use crate::process;

/// The repository's latest release, as GitHub's API describes it.
const LATEST_RELEASE: &str = "https://api.github.com/repos/andreivinca/code-code/releases/latest";

/// Where the repository's releases keep their files; an installer is only taken from there.
const DOWNLOADS: &str = "https://github.com/andreivinca/code-code/releases/download/";

/// The version of this build of code-code.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// Whether this build can install a release itself: releases have an installer for
/// 64-bit Windows only. Elsewhere the release's page has its packages.
pub const CAN_INSTALL: bool = cfg!(all(windows, target_arch = "x86_64"));

/// A released version of code-code.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Release {
    /// The release's tag, such as `v0.0.14`.
    #[serde(rename = "tag_name")]
    pub tag: String,
    /// The release's page, with its notes and downloads.
    #[serde(rename = "html_url")]
    pub url: String,
    /// The files attached to the release.
    #[serde(default)]
    pub assets: Vec<Asset>,
}

/// A file attached to a release.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    #[serde(rename = "browser_download_url")]
    pub url: String,
    /// `sha256:<hex>`, as GitHub computed it when the file was uploaded.
    pub digest: Option<String>,
}

impl Release {
    /// The release's Windows installer, if it has one.
    pub fn installer(&self) -> Option<&Asset> {
        let name = format!("code-code-{}-x86_64-windows.msi", self.tag);
        self.assets.iter().find(|asset| asset.name == name)
    }
}

/// The latest release when it is newer than this build, else `None`. It waits
/// for the network, so call it off the UI thread.
pub fn newer_release() -> anyhow::Result<Option<Release>> {
    let mut command = process::command(system_tool("curl"));
    command.args(["-fsSL", "--max-time", "20", "-H", "Accept: application/vnd.github+json", LATEST_RELEASE]);
    let json = process::output_of(command).context("Could not ask GitHub for the latest release")?;
    let release: Release = serde_json::from_str(&json).context("GitHub's answer has no release")?;
    Ok(is_newer(&release.tag, CURRENT).then_some(release))
}

/// Download the installer of `release` into the temporary folder and check it is the
/// file GitHub has: the release's own, with the digest GitHub computed. Waits for the
/// network, so call it off the UI thread.
pub fn download_installer(release: &Release) -> anyhow::Result<PathBuf> {
    let asset = release.installer().ok_or_else(|| anyhow!("code-code {} has no Windows installer", release.tag))?;
    ensure!(asset.url.starts_with(DOWNLOADS), "The installer of code-code {} is not in the repository's releases", release.tag);
    let digest = asset.digest.as_deref().and_then(|digest| digest.strip_prefix("sha256:")).ok_or_else(|| anyhow!("GitHub has no digest of {}", asset.name))?;
    let path = std::env::temp_dir().join(&asset.name);
    run_quietly(&system_tool("curl"), &["-fsSL", "--retry", "2", "-o", &path.to_string_lossy(), &asset.url]).with_context(|| format!("Could not download {}", asset.name))?;
    let downloaded = sha256(&path).with_context(|| format!("Could not read {}", path.display()))?;
    if !downloaded.eq_ignore_ascii_case(digest) {
        let _ = std::fs::remove_file(&path);
        anyhow::bail!("The download of {} is not the file of the release", asset.name);
    }
    Ok(path)
}

/// Start the downloaded `installer` and leave it running. Over a code-code it installed
/// before, it runs without its dialogs, keeps the options chosen then, and with
/// `relaunch` opens code-code once it is done; it closes the code-codes still running
/// as it needs. A code-code that was unpacked from a package gets the installer's
/// dialogs, to choose its options.
pub fn start_installer(installer: &Path, relaunch: bool) -> anyhow::Result<()> {
    let mut command = std::process::Command::new(system_tool("msiexec"));
    command.arg("/i").arg(installer);
    if is_installed() {
        command.args(["/passive", "/norestart"]);
        if relaunch {
            command.arg("RELAUNCH=1");
        }
    }
    command.spawn().with_context(|| format!("Could not start the installer {}", installer.display()))?;
    Ok(())
}

/// Whether this code-code is the one the installer installed, in
/// `%LOCALAPPDATA%\Programs\code-code` (installer/code-code.wxs).
fn is_installed() -> bool {
    let installed = dirs::data_local_dir().map(|dir| dir.join("Programs").join("code-code"));
    let running = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf));
    match (installed.and_then(|dir| dir.canonicalize().ok()), running.and_then(|dir| dir.canonicalize().ok())) {
        (Some(installed), Some(running)) => installed == running,
        _ => false,
    }
}

/// The SHA-256 of the file at `path`, in lowercase hex.
fn sha256(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex(&hasher.finalize()))
}

/// Whether the release tagged `tag` (`v0.0.14`) is a later version than `current` (`0.0.13`).
fn is_newer(tag: &str, current: &str) -> bool {
    version_numbers(tag) > version_numbers(current)
}

/// The numbers of a version such as `v1.2.3` or `1.2.3-beta`, most significant first.
fn version_numbers(version: &str) -> Vec<u64> {
    let version = version.trim().trim_start_matches(['v', 'V']);
    let release = version.split(['-', '+']).next().unwrap_or_default();
    release.split('.').map(|part| part.parse().unwrap_or(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::{Release, is_newer};

    #[test]
    fn a_later_tag_is_newer() {
        assert!(is_newer("v0.0.14", "0.0.13"));
        assert!(is_newer("v0.1.0", "0.0.13"));
        assert!(is_newer("0.0.13.1", "0.0.13"));
    }

    #[test]
    fn the_same_or_an_earlier_tag_is_not_newer() {
        assert!(!is_newer("v0.0.13", "0.0.13"));
        assert!(!is_newer("v0.0.9", "0.0.13"));
        assert!(!is_newer("v0.0.13-beta", "0.0.13"));
    }

    #[test]
    fn the_installer_is_the_windows_msi_of_the_tag() {
        let json = r#"{"tag_name": "v0.0.18", "html_url": "https://github.com/andreivinca/code-code/releases/tag/v0.0.18", "assets": [
            {"name": "code-code-v0.0.18-x86_64-windows.zip", "browser_download_url": "https://github.com/andreivinca/code-code/releases/download/v0.0.18/code-code-v0.0.18-x86_64-windows.zip", "digest": "sha256:aa"},
            {"name": "code-code-v0.0.18-x86_64-windows.msi", "browser_download_url": "https://github.com/andreivinca/code-code/releases/download/v0.0.18/code-code-v0.0.18-x86_64-windows.msi", "digest": "sha256:bb"}
        ]}"#;
        let release: Release = serde_json::from_str(json).unwrap();
        assert_eq!(release.installer().map(|asset| asset.digest.as_deref()), Some(Some("sha256:bb")));
    }

    #[test]
    fn a_release_without_an_installer_has_none() {
        let json = r#"{"tag_name": "v0.0.16", "html_url": "https://github.com/andreivinca/code-code/releases/tag/v0.0.16"}"#;
        let release: Release = serde_json::from_str(json).unwrap();
        assert_eq!(release.installer(), None);
    }
}
