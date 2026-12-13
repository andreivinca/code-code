//! Whether a newer code-code has been released: the latest GitHub release of the
//! repository, asked for with the same `curl` that downloads the plugins' tools.

use anyhow::Context as _;
use serde::Deserialize;

use crate::install::system_tool;
use crate::process;

/// The repository's latest release, as GitHub's API describes it.
const LATEST_RELEASE: &str = "https://api.github.com/repos/andreivinca/code-code/releases/latest";

/// The version of this build of code-code.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// A released version of code-code.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Release {
    /// The release's tag, such as `v0.0.14`.
    #[serde(rename = "tag_name")]
    pub tag: String,
    /// The release's page, with its notes and downloads.
    #[serde(rename = "html_url")]
    pub url: String,
}

/// The latest release when it is newer than this build, else `None`. It waits
/// for the network, so call it off the UI thread.
pub fn newer_release() -> anyhow::Result<Option<Release>> {
    let mut command = process::command(&system_tool("curl"));
    command.args(["-fsSL", "--max-time", "20", "-H", "Accept: application/vnd.github+json", LATEST_RELEASE]);
    let json = process::output_of(command).context("Could not ask GitHub for the latest release")?;
    let release: Release = serde_json::from_str(&json).context("GitHub's answer has no release")?;
    Ok(is_newer(&release.tag, CURRENT).then_some(release))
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
    use super::is_newer;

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
}
