//! Path helpers shared by the parsers, git and the views.

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

/// A native, lexical path: Windows separators and extended prefixes, dots and parent segments normalized.
pub fn normalize(path: &Path) -> PathBuf {
    let path = if cfg!(windows) {
        strip_unc(PathBuf::from(path.to_string_lossy().replace('/', "\\")))
    } else {
        path.to_path_buf()
    };
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                match normalized.components().next_back() {
                    Some(Component::Normal(_)) => {
                        normalized.pop();
                    }
                    Some(Component::RootDir) => {}
                    _ => {
                        normalized.push("..");
                    }
                }
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    if normalized.as_os_str().is_empty() && !path.as_os_str().is_empty() {
        normalized.push(".");
    }
    normalized
}

/// Whether two paths name the same file (Windows paths compare without case).
pub fn same_path(a: &Path, b: &Path) -> bool {
    same_text(normalize(a).as_os_str(), normalize(b).as_os_str())
}

/// Compare absolute folders reported by a remote host. Windows canonicalization
/// adds an extended prefix that the IDE's project directory may omit.
pub fn same_remote_folder(root: &str, dir: &Path) -> bool {
    let dir = dir.to_string_lossy();
    if root.starts_with("//") || root.starts_with(r"\\") || root.as_bytes().get(1) == Some(&b':') {
        let windows = |path: &str| strip_unc(PathBuf::from(path.replace('/', "\\")));
        let (root, dir) = (windows(root), windows(&dir));
        return root.to_string_lossy().trim_end_matches('\\').eq_ignore_ascii_case(dir.to_string_lossy().trim_end_matches('\\'));
    }
    root.trim_end_matches('/') == dir.trim_end_matches('/')
}

/// A form of `path` that equals another's exactly when [`same_path`] says they name
/// the same file, to look paths up in maps: normalized, and lowercased on Windows.
pub fn key(path: &Path) -> PathBuf {
    let normalized = normalize(path);
    match cfg!(windows) {
        true => PathBuf::from(normalized.to_string_lossy().to_ascii_lowercase()),
        false => normalized,
    }
}

/// Whether two path texts are equal under the platform's rules (without case on Windows).
fn same_text(a: &OsStr, b: &OsStr) -> bool {
    if cfg!(windows) {
        a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
    } else {
        a == b
    }
}

/// The canonical form of `path`, without the `\\?\` prefix Windows adds to it.
pub fn canonical(path: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(path).or_else(|_| std::fs::canonicalize(normalize(path))).ok().map(|path| normalize(&path))
}

/// The canonical form of `path` when it exists, else its normalized spelling.
pub fn canonical_or_normalized(path: &Path) -> PathBuf {
    canonical(path).unwrap_or_else(|| normalize(path))
}

pub fn strip_unc(path: PathBuf) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    match s.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => path,
    }
}

/// The relative path below `base`, using the platform's path identity rules.
pub fn relative_to(path: &Path, base: &Path) -> Option<PathBuf> {
    let (path, base) = (normalize(path), normalize(base));
    let mut components = path.components();
    for expected in base.components() {
        let actual = components.next()?;
        if !same_text(actual.as_os_str(), expected.as_os_str()) {
            return None;
        }
    }
    Some(components.collect())
}

/// Whether `path` is `dir` or inside it, by their spelling on any platform: either
/// slash, and without case for a Windows path. For the paths of another machine,
/// which this one cannot normalize.
pub fn spelled_within(path: &str, dir: &str) -> bool {
    spelled_below(path, dir).is_some()
}

/// `path` below `dir`, by their spelling as [`spelled_within`] compares them:
/// what follows `dir` in `path`, in `path`'s own spelling and case, without the
/// separator between them; "" for `dir` itself, `None` when `path` isn't in it.
pub fn spelled_below<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
    let (spelled, dir) = (path.replace('\\', "/"), dir.replace('\\', "/"));
    let dir = dir.trim_end_matches('/');
    let windows = dir.as_bytes().get(1) == Some(&b':') || dir.starts_with("//");
    let (spelled, dir) = match windows {
        true => (spelled.to_ascii_lowercase(), dir.to_ascii_lowercase()),
        false => (spelled, dir.to_string()),
    };
    let rest = spelled.strip_prefix(&dir)?;
    if !rest.is_empty() && !rest.starts_with('/') {
        return None;
    }
    Some(path[dir.len()..].trim_start_matches(['/', '\\']))
}

/// The file `rel` of another machine's folder `dir`, as that machine writes
/// paths (Windows' too): `rel` itself when it is whole.
pub fn spelled_join(dir: &str, rel: &str) -> String {
    let whole = rel.starts_with(['/', '\\']) || rel.as_bytes().get(1) == Some(&b':');
    if whole {
        return rel.to_owned();
    }
    let separator = if dir.contains('\\') && !dir.contains('/') {
        '\\'
    } else {
        '/'
    };
    format!("{}{separator}{rel}", dir.trim_end_matches(['/', '\\']))
}

/// The folder of `path`: `path` when it is a folder, else the folder holding it
/// (`path` again when none does).
pub fn folder_of(path: &Path) -> &Path {
    if path.is_dir() {
        return path;
    }
    path.parent().unwrap_or(path)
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

/// code-code's folder in the user's config, where its settings are; `None` where the
/// system has no config folder.
pub fn config_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("code-code"))
}

/// The file `program` names in a folder of the `PATH`, if one has it.
pub fn find_on_path(program: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths).map(|dir| dir.join(program)).find(|p| p.is_file())
}

/// The file name of the program `name` on this system: with `.exe` on Windows.
pub fn program_name(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

/// The program `name` in a folder of the `PATH`, if one has it.
pub fn find_program(name: &str) -> Option<PathBuf> {
    find_on_path(&program_name(name))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{can_move_into, canonical, key, moved, normalize, relative_to, same_path, same_remote_folder, spelled_below, spelled_join, spelled_within};

    #[test]
    fn normalizes_dot_segments_without_losing_relative_parents() {
        assert_eq!(normalize(Path::new("a/./b/../c/")), PathBuf::from("a").join("c"));
        assert_eq!(normalize(Path::new("a/../../b")), PathBuf::from("..").join("b"));
        assert_eq!(normalize(Path::new("a/..")), PathBuf::from("."));
        assert!(canonical(Path::new(".")).is_some());
        assert!(same_path(Path::new("a/./b/../c"), Path::new("a/c")));
        assert_eq!(relative_to(Path::new("a/b/c"), Path::new("a/b")), Some(PathBuf::from("c")));
        assert_eq!(relative_to(Path::new("a/bb/c"), Path::new("a/b")), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_identity_accepts_slashes_case_unc_and_extended_paths() {
        assert!(same_path(Path::new(r"E:\Repo\App.slnx"), Path::new("e:/repo/./src/../App.slnx")));
        assert!(same_path(Path::new(r"\\?\E:\Repo\"), Path::new("e:/repo")));
        assert!(same_path(Path::new(r"\\?\UNC\Server\Share\App.slnx"), Path::new("//server/share/App.slnx")));
        assert_eq!(relative_to(Path::new("e:/REPO/src/App.cs"), Path::new(r"E:\Repo\")), Some(PathBuf::from("src").join("App.cs")));
        assert_eq!(relative_to(Path::new("E:/RepoOther/App.cs"), Path::new(r"E:\Repo")), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn unix_identity_preserves_case_and_literal_backslashes() {
        assert!(!same_path(Path::new("/repo/App"), Path::new("/repo/app")));
        assert!(!same_path(Path::new(r"/repo/a\b"), Path::new("/repo/a/b")));
    }

    #[test]
    fn remote_chat_roots_match_the_project_folder_on_any_client() {
        assert!(same_remote_folder(r"\\?\C:\Repo\App", Path::new("c:/repo/app/")));
        assert!(same_remote_folder(r"\\?\UNC\Server\Share\App", Path::new(r"\\server\share\App")));
        assert!(!same_remote_folder(r"\\?\C:\Repo\App", Path::new(r"C:\Repo")));
        assert!(!same_remote_folder(r"\\?\C:\Repo", Path::new(r"D:\Repo")));
        assert!(same_remote_folder("/repo/App", Path::new("/repo/App/")));
        assert!(!same_remote_folder("/repo/App", Path::new("/repo/app")));
        assert!(!same_remote_folder(r"/repo/a\b", Path::new("/repo/a/b")));
    }

    #[test]
    fn paths_of_any_platform_are_within_their_folders_by_spelling() {
        assert!(spelled_within("C:/Users/Me/Repo/src/App.cs", r"c:\users\me\repo\"));
        assert!(spelled_within(r"C:\Users\Me\Repo", r"C:\Users\Me\Repo"));
        assert!(!spelled_within(r"C:\Users\Me\RepoOther\App.cs", r"C:\Users\Me\Repo"));
        assert!(spelled_within("/home/me/repo/src/app.ts", "/home/me/repo"));
        assert!(!spelled_within("/home/me/Repo/src/app.ts", "/home/me/repo"));
        assert!(!spelled_within("/home/me/repo2", "/home/me/repo"));
    }

    #[test]
    fn a_path_below_a_folder_keeps_its_own_spelling() {
        assert_eq!(spelled_below("/api/src/main.rs", "/api"), Some("src/main.rs"));
        assert_eq!(spelled_below("/api2/src/main.rs", "/api"), None);
        assert_eq!(spelled_below("/api", "/api/"), Some(""));
        assert_eq!(spelled_below("/etc/hosts", "/"), Some("etc/hosts"));
        assert_eq!(spelled_below(r"C:\Work\Api\Src\Main.cs", "c:/work/api"), Some(r"Src\Main.cs"));
        assert_eq!(spelled_below(r"C:\Work\Api2\Main.cs", r"C:\Work\Api"), None);
        assert_eq!(spelled_below(r"D:\Main.cs", r"D:\"), Some("Main.cs"));
        assert_eq!(spelled_below(r"\\Server\Share\Api\Main.cs", "//server/share"), Some(r"Api\Main.cs"));
        assert_eq!(spelled_below(r"\\Server\Shared\Main.cs", "//server/share"), None);
    }

    #[test]
    fn a_file_is_named_as_its_machine_names_it() {
        assert_eq!(spelled_join("/home/me/api", "src/session.rs"), "/home/me/api/src/session.rs");
        assert_eq!(spelled_join("/", "etc/hosts"), "/etc/hosts");
        assert_eq!(spelled_join("C:\\work\\api\\", "src\\session.rs"), "C:\\work\\api\\src\\session.rs");
        assert_eq!(spelled_join("C:\\", "src\\session.rs"), "C:\\src\\session.rs");
        assert_eq!(spelled_join(r"\\server\share", "api"), r"\\server\share\api");
        assert_eq!(spelled_join("C:\\work\\api", "D:\\other.rs"), "D:\\other.rs");
        assert_eq!(spelled_join("/home/me/api", "/etc/hosts"), "/etc/hosts");
    }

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

    #[test]
    fn paths_have_the_same_key_exactly_when_they_name_the_same_file() {
        let paths = ["/src/app", "/src/./app", "/src/lib/../app", "/src/App", "/src/app/main.rs"].map(Path::new);
        for a in paths {
            for b in paths {
                assert_eq!(key(a) == key(b), same_path(a, b), "{} and {}", a.display(), b.display());
            }
        }
    }
}
