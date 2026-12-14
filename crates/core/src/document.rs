//! Reading and writing text files without changing their encoding details:
//! a UTF-8 BOM and CRLF line endings are kept exactly as they were.

use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextFormat {
    pub bom: bool,
    pub crlf: bool,
}

/// Load a file as `\n`-normalized text plus the format to write it back with.
pub fn load(path: &Path) -> std::io::Result<(String, TextFormat)> {
    let bytes = std::fs::read(path)?;
    let (bytes, bom) = match bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        Some(rest) => (rest.to_vec(), true),
        None => (bytes, false),
    };
    if bytes.iter().take(8000).any(|b| *b == 0) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "binary file"));
    }
    let text = match String::from_utf8(bytes) {
        Ok(t) => t,
        // Legacy encodings: show as Latin-1 rather than refusing to open.
        Err(e) => e.into_bytes().iter().map(|&b| b as char).collect(),
    };
    let crlf = text.contains("\r\n");
    Ok((text.replace("\r\n", "\n"), TextFormat { bom, crlf }))
}

pub fn save(path: &Path, text: &str, format: TextFormat) -> std::io::Result<()> {
    let mut out = Vec::with_capacity(text.len() + 3);
    if format.bom {
        out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    }
    if format.crlf {
        out.extend_from_slice(text.replace("\r\n", "\n").replace('\n', "\r\n").as_bytes());
    } else {
        out.extend_from_slice(text.as_bytes());
    }
    std::fs::write(path, out)
}

/// Tree-sitter grammar name for a file, as known by the editor component.
pub fn language_for(path: &Path) -> &'static str {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_ascii_lowercase();
    let ext = crate::paths::extension(path);
    match ext.as_str() {
        "cs" | "csx" => "csharp",
        "json" | "slnlaunch" | "jsonc" => "json",
        // There is no XML grammar; HTML highlights tags and attributes well enough.
        "csproj" | "fsproj" | "vbproj" | "esproj" | "props" | "targets" | "xml" | "config" | "resx" | "slnx" | "xaml" | "axaml" | "nuspec" | "html" | "htm" | "cshtml" | "razor" | "user" | "manifest" => "html",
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

/// Whether `path` is a Markdown file, which can be shown rendered.
pub fn is_markdown(path: &Path) -> bool {
    language_for(path) == "markdown"
}

/// Whether `path` is a web page, which a browser can show.
pub fn is_web_page(path: &Path) -> bool {
    matches!(crate::paths::extension(path).as_str(), "html" | "htm")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_bom_and_crlf() {
        let path = std::env::temp_dir().join(format!("code-code-doc-{}.cs", std::process::id()));
        std::fs::write(&path, b"\xEF\xBB\xBFclass A\r\n{\r\n}\r\n").unwrap();
        let (text, format) = load(&path).unwrap();
        assert_eq!(text, "class A\n{\n}\n");
        assert_eq!(format, TextFormat { bom: true, crlf: true });
        save(&path, &text, format).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"\xEF\xBB\xBFclass A\r\n{\r\n}\r\n");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn web_pages_are_html_files_only() {
        assert!(is_web_page(Path::new("/tmp/mockup.html")));
        assert!(is_web_page(Path::new("INDEX.HTM")));
        assert!(!is_web_page(Path::new("App.csproj")));
        assert!(!is_web_page(Path::new("page.cshtml")));
    }
}
