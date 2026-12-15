//! Translating between the IDE and the protocol: paths and `file:` URIs, and
//! columns, which the protocol counts in UTF-16 code units.

use std::path::{Path, PathBuf};

use anyhow::anyhow;
use lsp_types::{Position, Uri};

/// The `file:` URI of an absolute path.
pub fn uri_from_path(path: &Path) -> anyhow::Result<Uri> {
    let url = url::Url::from_file_path(path).map_err(|()| anyhow!("Not an absolute path: {}", path.display()))?;
    url.as_str().parse().map_err(|e| anyhow!("Not a valid URI for {}: {e:?}", path.display()))
}

/// The path a `file:` URI names; `None` for other schemes.
pub fn path_from_uri(uri: &Uri) -> Option<PathBuf> {
    let url = url::Url::parse(uri.as_str()).ok()?;
    if url.scheme() != "file" {
        return None;
    }
    url.to_file_path().ok().or_else(|| with_plain_drive_colon(&url)?.to_file_path().ok())
}

/// VS Code's form of a Windows path, `file:///c%3A/...`, with the drive's colon
/// spelled out, which is the form a path is read from.
fn with_plain_drive_colon(url: &url::Url) -> Option<url::Url> {
    let path = url.path();
    let rest = path.strip_prefix('/')?;
    let drive = rest.get(..1).filter(|d| d.chars().all(|c| c.is_ascii_alphabetic()))?;
    let after = rest.get(1..)?;
    let after = after.strip_prefix("%3A").or_else(|| after.strip_prefix("%3a"))?;
    let mut url = url.clone();
    url.set_path(&format!("/{drive}:{after}"));
    Some(url)
}

/// The UTF-16 column of the character `byte_column` bytes into `line`.
pub fn utf16_column(line: &str, byte_column: usize) -> u32 {
    let end = (0..=byte_column.min(line.len())).rev().find(|&i| line.is_char_boundary(i)).unwrap_or(0);
    line[..end].encode_utf16().count() as u32
}

/// The column in characters of the UTF-16 column `utf16_column` of `line`.
pub fn char_column(line: &str, utf16_column: u32) -> u32 {
    let mut units = 0;
    let mut chars = 0;
    for c in line.chars() {
        if units >= utf16_column as usize {
            break;
        }
        units += c.len_utf16();
        chars += 1;
    }
    chars
}

/// Where the protocol `position` (a line and a UTF-16 column) is in `text`, in bytes;
/// the end of its line, or of the text, when it is past them.
pub fn byte_offset(text: &str, position: Position) -> usize {
    let mut line_start = 0;
    for _ in 0..position.line {
        match text[line_start..].find('\n') {
            Some(end) => line_start += end + 1,
            None => return text.len(),
        }
    }
    let line = text[line_start..].split('\n').next().unwrap_or_default();
    let line = line.strip_suffix('\r').unwrap_or(line);
    let mut units = 0;
    for (ix, c) in line.char_indices() {
        if units >= position.character as usize {
            return line_start + ix;
        }
        units += c.len_utf16();
    }
    line_start + line.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_count_utf16_units() {
        let line = "var s = \"😀é\"; x";
        let x = line.find('x').unwrap();
        assert_eq!(utf16_column(line, x), 15);
        assert_eq!(char_column(line, 15), 14);
        assert_eq!(utf16_column("abc", 10), 3);
        assert_eq!(char_column("abc", 10), 3);
    }

    #[test]
    fn protocol_positions_find_their_bytes() {
        let text = "ab\r\n😀x\nlast";
        assert_eq!(byte_offset(text, Position::new(0, 1)), 1);
        assert_eq!(byte_offset(text, Position::new(0, 9)), 2);
        assert_eq!(&text[byte_offset(text, Position::new(1, 2))..], "x\nlast");
        assert_eq!(byte_offset(text, Position::new(2, 4)), text.len());
        assert_eq!(byte_offset(text, Position::new(7, 0)), text.len());
    }

    #[cfg(unix)]
    #[test]
    fn paths_round_trip_through_uris() {
        let path = Path::new("/home/me/My App/Program.cs");
        let uri = uri_from_path(path).unwrap();
        assert_eq!(uri.as_str(), "file:///home/me/My%20App/Program.cs");
        assert_eq!(path_from_uri(&uri), Some(path.to_path_buf()));
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_come_back_from_either_uri_form() {
        let path = Path::new(r"C:\src\My App\Program.cs");
        assert_eq!(path_from_uri(&uri_from_path(path).unwrap()), Some(path.to_path_buf()));
        let encoded: Uri = "file:///c%3A/src/My%20App/Program.cs".parse().unwrap();
        assert_eq!(path_from_uri(&encoded), Some(PathBuf::from(r"c:\src\My App\Program.cs")));
    }

    #[test]
    fn other_schemes_have_no_path() {
        let uri: Uri = "https://example.com/a.cs".parse().unwrap();
        assert_eq!(path_from_uri(&uri), None);
    }
}
