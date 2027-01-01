//! Complete a write beside its destination before replacing the previous file.
use std::fs::Permissions;
use std::io::{self, Write};
use std::path::Path;

use tempfile::Builder;

const PARTIAL_PREFIX: &str = ".code-code-";
const PARTIAL_RANDOM: usize = 12;
const PARTIAL_SUFFIX: &str = ".partial";

/// Scans and file notifications ignore only the naming pattern used by our writer.
pub fn is_partial(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix(PARTIAL_PREFIX))
        .and_then(|name| name.strip_suffix(PARTIAL_SUFFIX))
        .is_some_and(|random| random.len() == PARTIAL_RANDOM && random.bytes().all(|byte| byte.is_ascii_alphanumeric()))
}

/// Write on the destination's filesystem so persisting the result can rename it.
fn partial_file(dir: &Path, builder: &mut Builder<'_, '_>) -> io::Result<tempfile::NamedTempFile> {
    builder.prefix(PARTIAL_PREFIX).rand_bytes(PARTIAL_RANDOM).suffix(PARTIAL_SUFFIX).tempfile_in(dir)
}

/// Save application state as private JSON, creating the application directory on first use.
pub fn save_json(path: &Path, value: &impl serde::Serialize) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    write_private(path, &serde_json::to_vec_pretty(value)?)
}

/// Application files use the temporary file's private permissions, even on replacement.
pub fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    replace(path, bytes, &mut Builder::new(), None)
}

/// Write a private application file that is not there yet, creating the application directory on
/// first use; [`io::ErrorKind::AlreadyExists`] when it is there, as another process may have
/// written it meanwhile.
pub fn write_new_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(parent)?;
    let mut file = partial_file(parent, &mut Builder::new())?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist_noclobber(path)?;
    Ok(())
}

/// Preserve an existing document's permissions. New documents respect the user's umask.
pub fn write_document(path: &Path, bytes: &[u8], permissions: Option<Permissions>) -> io::Result<()> {
    let mut builder = Builder::new();
    #[cfg(unix)]
    if permissions.is_none() {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(Permissions::from_mode(0o666));
    }
    replace(path, bytes, &mut builder, permissions)
}

/// Put the complete file in the destination's place. On Windows, tempfile's `persist` fails while
/// the destination is open elsewhere, as it is for a moment in another writer; `rename` does not.
fn replace(path: &Path, bytes: &[u8], builder: &mut Builder<'_, '_>, permissions: Option<Permissions>) -> io::Result<()> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mut file = partial_file(parent, builder)?;
    file.write_all(bytes)?;
    if let Some(permissions) = permissions {
        file.as_file().set_permissions(permissions)?;
    }
    file.as_file().sync_all()?;
    let (_, partial) = file.keep()?;
    std::fs::rename(&partial, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&partial);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_writer_names_match_the_partial_file_pattern() {
        let dir = tempfile::tempdir().unwrap();
        let file = partial_file(dir.path(), &mut Builder::new()).unwrap();
        assert!(is_partial(file.path()));
        assert!(!is_partial(Path::new("notes.code-code-partial")));
        assert!(!is_partial(Path::new(".code-code-report.partial")));
    }

    #[test]
    fn concurrent_replacements_leave_one_complete_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings");
        let versions = [vec![1; 16_384], vec![2; 32_768]];
        let start = std::sync::Barrier::new(versions.len());
        std::thread::scope(|scope| {
            for version in &versions {
                scope.spawn(|| {
                    start.wait();
                    write_private(&path, version).unwrap();
                });
            }
        });
        assert!(versions.contains(&std::fs::read(path).unwrap()));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_file_open_elsewhere_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings");
        write_private(&path, b"old").unwrap();
        let reader = std::fs::File::open(&path).unwrap();
        write_private(&path, b"new").unwrap();
        assert_eq!(std::io::read_to_string(reader).unwrap(), "old");
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_failed_replacement_leaves_no_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("directory");
        std::fs::create_dir(&target).unwrap();
        assert!(write_private(&target, b"new").is_err());
        assert!(target.is_dir());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn private_files_stay_private_when_replacing_an_older_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings");
        std::fs::write(&path, "old").unwrap();
        std::fs::set_permissions(&path, Permissions::from_mode(0o644)).unwrap();
        write_private(&path, b"new").unwrap();
        assert_eq!(std::fs::metadata(path).unwrap().permissions().mode() & 0o077, 0);
    }
}
