//! File types and previews. Reading and writing text keeps its encoding details:
//! a UTF-8 BOM, CRLF line endings and a legacy (Latin-1) encoding are kept exactly
//! as they were.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextFormat {
    pub bom: bool,
    pub crlf: bool,
    /// The file is not UTF-8: each of its bytes is read as the Latin-1 character of
    /// that value, and written back as that byte.
    #[serde(default)]
    pub latin1: bool,
}

/// What a file held when it was last read or written, to tell whether something
/// else wrote it since.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskVersion(u64);

impl DiskVersion {
    fn of(bytes: &[u8]) -> Self {
        let mut hasher = DefaultHasher::new();
        bytes.hash(&mut hasher);
        Self(hasher.finish())
    }
}

/// A text file as it was read.
pub struct Loaded {
    /// The text, with `\n` line ends.
    pub text: String,
    /// How to write it back.
    pub format: TextFormat,
    pub version: DiskVersion,
}

/// A NUL near the beginning rules out opening the contents in the text editor.
pub fn is_binary(bytes: &[u8]) -> bool {
    let content = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    content.iter().take(8000).any(|b| *b == 0)
}

/// Read a file as `\n`-normalized text, with the format to write it back with and
/// the version of the file that was read.
pub fn read(path: &Path) -> io::Result<Loaded> {
    let bytes = std::fs::read(path)?;
    if is_binary(&bytes) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "binary file"));
    }
    let version = DiskVersion::of(&bytes);
    let (bytes, bom) = match bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        Some(rest) => (rest.to_vec(), true),
        None => (bytes, false),
    };
    let (text, latin1) = match String::from_utf8(bytes) {
        Ok(t) => (t, false),
        // Legacy encodings: show as Latin-1 rather than refusing to open.
        Err(e) => (e.into_bytes().iter().map(|&b| b as char).collect(), true),
    };
    let crlf = text.contains("\r\n");
    Ok(Loaded { text: text.replace("\r\n", "\n"), format: TextFormat { bom, crlf, latin1 }, version })
}

/// Load a file as `\n`-normalized text plus the format to write it back with.
pub fn load(path: &Path) -> io::Result<(String, TextFormat)> {
    read(path).map(|loaded| (loaded.text, loaded.format))
}

/// The version of the file at `path` as it is now; `None` when there is no file.
pub(crate) fn disk_version(path: &Path) -> io::Result<Option<DiskVersion>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(DiskVersion::of(&bytes))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Write `text` to the file at `path` in `format`; returns the version written.
/// The file is replaced once the new contents are complete.
pub fn save(path: &Path, text: &str, format: TextFormat) -> io::Result<DiskVersion> {
    let bytes = encode(text, format)?;
    replace_file(path, &bytes)?;
    Ok(DiskVersion::of(&bytes))
}

/// The bytes of `text` written in `format`. Fails for a Latin-1 file whose text holds
/// a character Latin-1 does not have.
fn encode(text: &str, format: TextFormat) -> io::Result<Vec<u8>> {
    let text = match format.crlf {
        true => text.replace("\r\n", "\n").replace('\n', "\r\n"),
        false => text.to_string(),
    };
    let mut out = Vec::with_capacity(text.len() + 3);
    if format.bom {
        out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    }
    if !format.latin1 {
        out.extend_from_slice(text.as_bytes());
        return Ok(out);
    }
    for c in text.chars() {
        let byte = u8::try_from(u32::from(c))
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, format!("'{c}' cannot be written in the file's encoding (Latin-1)")))?;
        out.push(byte);
    }
    Ok(out)
}

/// Put `bytes` in the file at `path`, which is never left half written: they go to a
/// file beside it, which then takes its place with its permissions. A symbolic link
/// keeps pointing at the file it names, which is the one written. A file with other
/// hard links is written in place instead, so that every link still shows it.
fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let metadata = std::fs::metadata(&target).ok();
    if metadata.as_ref().is_some_and(has_other_links) {
        return std::fs::write(&target, bytes);
    }
    code_code_storage::write_document(&target, bytes, metadata.map(|m| m.permissions()))
}

#[cfg(unix)]
fn has_other_links(metadata: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    metadata.nlink() > 1
}

#[cfg(not(unix))]
fn has_other_links(_: &std::fs::Metadata) -> bool {
    false
}

/// Tree-sitter grammar name for a file, as known by the editor component.
pub fn language_for(path: &Path) -> &'static str {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_ascii_lowercase();
    let ext = crate::paths::extension(path);
    match ext.as_str() {
        "cs" | "csx" => "csharp",
        "json" | "slnlaunch" | "jsonc" => "json",
        // There is no XML grammar; HTML highlights tags and attributes well enough.
        "csproj" | "fsproj" | "vbproj" | "esproj" | "props" | "targets" | "xml" | "svg" | "config" | "resx" | "slnx" | "xaml" | "axaml" | "nuspec" | "html" | "htm" | "cshtml" | "razor" | "user" | "manifest" => "html",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "tsx",
        "css" | "scss" | "less" => "css",
        "yml" | "yaml" => "yaml",
        "md" | "markdown" => "markdown",
        "sh" | "bash" => "bash",
        "sql" => "sql",
        "toml" => "toml",
        "rs" => "rust",
        "py" => "python",
        _ if name == "dockerfile" => "bash",
        _ => "text",
    }
}

/// A text file that can be shown rendered or as editable source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewKind {
    Markdown,
    Svg,
}

/// The renderer offered alongside the editor, if any.
pub fn preview_kind(path: &Path) -> Option<PreviewKind> {
    match language_for(path) {
        "markdown" => Some(PreviewKind::Markdown),
        _ if is_svg(path) => Some(PreviewKind::Svg),
        _ => None,
    }
}

/// Whether `path` is an SVG image: text, which can be shown as its picture.
pub fn is_svg(path: &Path) -> bool {
    crate::paths::extension(path) == "svg"
}

/// Whether `path` is an image, which a tab shows as a picture. An SVG file is not:
/// it is text, which its tab shows rendered or as its source.
pub fn is_image(path: &Path) -> bool {
    matches!(crate::paths::extension(path).as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "tif" | "tiff")
}

/// Read a raster image for a remote viewer. Bound the transfer even if the
/// file grows between checking its length and reading it.
pub fn read_image(path: &Path) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(is_image(path), "Expected a supported raster image");
    read_bytes(path)
}

/// Original bytes for a read-only viewer. Never decode or normalize a binary transfer.
pub fn read_bytes(path: &Path) -> anyhow::Result<Vec<u8>> {
    use std::io::Read as _;

    const LIMIT: u64 = 16 * 1024 * 1024;
    let metadata = std::fs::metadata(path)?;
    anyhow::ensure!(metadata.is_file(), "Expected a regular file");
    anyhow::ensure!(metadata.len() <= LIMIT, "File exceeds the 16 MiB transfer limit");
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    std::fs::File::open(path)?.take(LIMIT + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() as u64 <= LIMIT, "File exceeds the 16 MiB transfer limit");
    Ok(bytes)
}

/// A link in a rendered Markdown document. Each viewer resolves file paths
/// relative to the document on the machine that owns it.
#[derive(Debug, PartialEq, Eq)]
pub enum MarkdownLink<'a> {
    Outside,
    File(&'a str),
    Nowhere,
}

/// Only web and mail links may be passed to another app.
pub fn markdown_link(url: &str) -> MarkdownLink<'_> {
    let lower = url.trim_start().to_ascii_lowercase();
    if ["https://", "http://", "mailto:"].iter().any(|scheme| lower.starts_with(scheme)) {
        return MarkdownLink::Outside;
    }
    let path = url.split('#').next().unwrap_or_default();
    if path.is_empty() || path.contains(':') {
        return MarkdownLink::Nowhere;
    }
    MarkdownLink::File(path)
}

/// Whether `path` is a web page, which a browser can show.
pub fn is_web_page(path: &Path) -> bool {
    matches!(crate::paths::extension(path).as_str(), "html" | "htm")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn round_trips_bom_and_crlf() {
        let path = std::env::temp_dir().join(format!("code-code-doc-{}.cs", std::process::id()));
        std::fs::write(&path, b"\xEF\xBB\xBFclass A\r\n{\r\n}\r\n").unwrap();
        let (text, format) = load(&path).unwrap();
        assert_eq!(text, "class A\n{\n}\n");
        assert_eq!(format, TextFormat { bom: true, crlf: true, latin1: false });
        save(&path, &text, format).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"\xEF\xBB\xBFclass A\r\n{\r\n}\r\n");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn pictures_are_images_and_svg_is_text() {
        assert!(is_image(Path::new("backgrounds/dusk-wires.png")));
        assert!(is_image(Path::new("PHOTO.JPG")));
        assert!(!is_image(Path::new("logo.svg")));
        assert!(!is_image(Path::new("README.md")));
    }

    #[test]
    fn web_pages_are_html_files_only() {
        assert!(is_web_page(Path::new("/tmp/mockup.html")));
        assert!(is_web_page(Path::new("INDEX.HTM")));
        assert!(!is_web_page(Path::new("App.csproj")));
        assert!(!is_web_page(Path::new("page.cshtml")));
    }

    /// An empty folder for the test `name`.
    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("code-code-document-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn a_file_that_is_not_utf8_is_written_back_in_its_encoding() {
        let path = folder("latin1").join("legacy.txt");
        std::fs::write(&path, b"caf\xE9\r\n").unwrap();
        let (text, format) = load(&path).unwrap();
        assert_eq!(text, "caf\u{e9}\n");
        assert!(format.latin1);
        save(&path, "d\u{e9}j\u{e0}\n", format).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"d\xE9j\xE0\r\n");
        assert!(save(&path, "\u{20ac}\n", format).is_err(), "a character Latin-1 does not have was written");
        assert_eq!(std::fs::read(&path).unwrap(), b"d\xE9j\xE0\r\n");
    }

    #[test]
    fn saving_tells_what_it_wrote_from_what_another_program_did() {
        let path = folder("versions").join("a.txt");
        std::fs::write(&path, "one\n").unwrap();
        let read = read(&path).unwrap();
        assert_eq!(disk_version(&path).unwrap(), Some(read.version));
        let written = save(&path, "two\n", read.format).unwrap();
        assert_eq!(disk_version(&path).unwrap(), Some(written));
        assert_ne!(written, read.version);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(disk_version(&path).unwrap(), None);
    }

    #[cfg(unix)]
    #[test]
    fn replacing_a_file_keeps_its_permissions_its_links_and_no_partial_file() {
        use std::os::unix::fs::PermissionsExt;

        let dir = folder("replace");
        let file = dir.join("script.sh");
        std::fs::write(&file, "old\n").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o750)).unwrap();
        replace_file(&file, b"new\n").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"new\n");
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o750);
        let link = dir.join("link.sh");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        replace_file(&link, b"through the link\n").unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read(&file).unwrap(), b"through the link\n");
        let hard = dir.join("hard.sh");
        std::fs::hard_link(&file, &hard).unwrap();
        replace_file(&hard, b"both names\n").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"both names\n");
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        assert_eq!(names.len(), 3, "{names:?}");
    }

    #[test]
    fn saving_never_overwrites_a_neighbor_with_the_old_partial_name() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("notes");
        let neighbor = dir.path().join("notes.code-code-partial");
        std::fs::write(&neighbor, "another writer").unwrap();
        replace_file(&file, b"saved").unwrap();
        assert_eq!(std::fs::read(&neighbor).unwrap(), b"another writer");
        assert_eq!(std::fs::read(&file).unwrap(), b"saved");
        assert!(!code_code_storage::is_partial(&neighbor));
    }

    #[test]
    fn web_and_mail_links_leave_the_app() {
        assert_eq!(markdown_link("https://example.com/a"), MarkdownLink::Outside);
        assert_eq!(markdown_link("HTTP://example.com"), MarkdownLink::Outside);
        assert_eq!(markdown_link("mailto:someone@example.com"), MarkdownLink::Outside);
    }

    #[test]
    fn file_links_keep_their_path_without_the_fragment() {
        assert_eq!(markdown_link("guide.md"), MarkdownLink::File("guide.md"));
        assert_eq!(markdown_link("../src/main.rs#L4"), MarkdownLink::File("../src/main.rs"));
        assert_eq!(markdown_link("/etc/hosts"), MarkdownLink::File("/etc/hosts"));
    }

    #[test]
    fn anchors_and_other_schemes_go_nowhere() {
        assert_eq!(markdown_link("#usage"), MarkdownLink::Nowhere);
        assert_eq!(markdown_link("file:///bin/sh"), MarkdownLink::Nowhere);
        assert_eq!(markdown_link("vscode://open"), MarkdownLink::Nowhere);
    }
}
