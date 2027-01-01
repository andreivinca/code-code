//! What tells this code-code from every other one, for the machines it connects to: made
//! the first time it is asked for and kept beside the settings, so the UIs of a machine and
//! its core say the same.

use std::io::ErrorKind;
use std::path::Path;

use anyhow::Context as _;

use crate::paths;

/// The file that keeps it.
const FILE: &str = "identity";

/// What tells this code-code from every other one.
pub fn own_identity() -> anyhow::Result<String> {
    kept_in(&paths::config_dir().context("There is no folder for code-code's settings")?)
}

/// The identity kept in `dir`, made when there is none.
fn kept_in(dir: &Path) -> anyhow::Result<String> {
    let file = dir.join(FILE);
    let made = uuid::Uuid::new_v4().to_string();
    let kept = match code_code_storage::write_new_private(&file, made.as_bytes()) {
        Ok(()) => return Ok(made),
        // Made before, or by another process of this machine meanwhile.
        Err(error) if error.kind() == ErrorKind::AlreadyExists => std::fs::read_to_string(&file),
        Err(error) => Err(error),
    };
    let kept = kept.with_context(|| format!("Could not keep what tells this code-code from others in {}", file.display()))?;
    Ok(kept.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::kept_in;

    #[test]
    fn an_identity_is_made_once() {
        let (dir, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let made = kept_in(dir.path()).unwrap();
        assert_eq!(kept_in(dir.path()).unwrap(), made);
        assert_ne!(kept_in(other.path()).unwrap(), made);
    }
}
