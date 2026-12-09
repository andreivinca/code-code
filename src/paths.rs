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

/// Where `path` is after `from` (a file, or a folder above it) moved to `to`;
/// `None` when the move does not concern it.
pub fn moved(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(from).ok()?;
    if rest.as_os_str().is_empty() {
        Some(to.to_path_buf())
    } else {
        Some(to.join(rest))
    }
}

/// Whether `from` can move into `folder`: it is not there already, and a folder
/// does not go into itself or a folder of its own.
pub fn can_move_into(from: &Path, folder: &Path) -> bool {
    !from.parent().is_some_and(|parent| same_path(parent, folder)) && !folder.starts_with(from)
}

/// The folder of `path` relative to `base`, with `/` separators ("" for a file directly in `base`).
pub fn relative_dir(path: &Path, base: &Path) -> String {
    path.parent().map(|p| p.strip_prefix(base).unwrap_or(p).to_string_lossy().replace('\\', "/")).unwrap_or_default()
}

/// The file `program` names in a folder of the `PATH`, if one has it.
pub fn find_on_path(program: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths).map(|dir| dir.join(program)).find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{can_move_into, moved};

    #[test]
    fn moving_a_file_or_its_folder_moves_its_path() {
        let file = Path::new("/r/App/Models/Order.cs");
        assert_eq!(moved(file, file, Path::new("/r/App/Models/Sale.cs")), Some(PathBuf::from("/r/App/Models/Sale.cs")));
        assert_eq!(moved(file, Path::new("/r/App/Models"), Path::new("/r/App/Domain")), Some(PathBuf::from("/r/App/Domain/Order.cs")));
        assert_eq!(moved(file, Path::new("/r/App/Mod"), Path::new("/r/App/X")), None);
    }

    #[test]
    fn nothing_moves_where_it_is_or_into_itself() {
        let folder = Path::new("/r/App/Models");
        assert!(can_move_into(Path::new("/r/App/Models/Order.cs"), Path::new("/r/App/Domain")));
        assert!(!can_move_into(Path::new("/r/App/Models/Order.cs"), folder));
        assert!(!can_move_into(folder, folder));
        assert!(!can_move_into(folder, Path::new("/r/App/Models/Sales")));
        assert!(!can_move_into(folder, Path::new("/r/App")));
        assert!(can_move_into(folder, Path::new("/r/Other")));
    }
}
