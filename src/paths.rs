//! Path helpers shared by the parsers, git and the views.

use std::path::{Path, PathBuf};

/// Whether two paths name the same file (Windows paths compare without case).
pub fn same_path(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
    } else {
        a == b
    }
}

/// The canonical form of `path`, without the `\\?\` prefix Windows adds to it.
pub fn canonical(path: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(path).ok().map(strip_unc)
}

pub fn strip_unc(path: PathBuf) -> PathBuf {
    let s = path.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => path,
    }
}

/// The last component of `path` as text ("" when it has none).
pub fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The extension of `path` in lower case ("" when it has none).
pub fn extension(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase()
}

/// The folder of `path` relative to `base`, with `/` separators ("" for a file directly in `base`).
pub fn relative_dir(path: &Path, base: &Path) -> String {
    path.parent().map(|p| p.strip_prefix(base).unwrap_or(p).to_string_lossy().replace('\\', "/")).unwrap_or_default()
}
