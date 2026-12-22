//! Reading documents from a workspace. The caller supplies the connection
//! and the project or thread binding.

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use code_code_core::events::DocumentId;
use code_code_core::workspace::{Command, Reply};
use serde::Deserialize;
use serde_json::{Value, json};

/// The most lines of a file to read at once.
pub const FILE_LINES: usize = 2000;

/// All the lines as the machine's editor has them.
pub struct FileText {
    pub text: String,
    pub unsaved: bool,
}

#[derive(Deserialize)]
struct FilePage {
    line_count: usize,
    path: String,
    total_lines: usize,
    #[serde(default)]
    final_newline: bool,
    /// The number of the first line, from 1.
    start_line: usize,
    text: String,
    /// Whether the editor there holds changes not saved yet.
    #[serde(default)]
    unsaved: bool,
}

/// The original bytes of a desktop image tab.
pub async fn image_bytes<F: Future<Output = Result<Reply>>>(id: DocumentId, send: impl FnOnce(Command) -> F) -> Result<Vec<u8>> {
    match send(Command::ImageBytes { id }).await? {
        Reply::Bytes(bytes) => Ok(bytes),
        _ => anyhow::bail!("The workspace did not send the image"),
    }
}

/// Binary transfers preserve every byte, including NUL and non-UTF-8 data.
/// Image requests also work with servers predating general binary reads.
pub async fn read_bytes<F: Future<Output = Result<Value>>>(path: &str, request: impl FnOnce(Value) -> F) -> Result<Vec<u8>> {
    let image = code_code_core::document::is_image(std::path::Path::new(path));
    let (option, key) = if image {
        ("image", "image_base64")
    } else {
        ("binary", "bytes_base64")
    };
    let reply = request(json!({ "path": path, (option): true, "line_count": 0 })).await?;
    let encoded = reply[key].as_str().ok_or_else(|| anyhow::anyhow!("Update code-code on the machine to read binary files."))?;
    Ok(BASE64.decode(encoded)?)
}

/// An inline Markdown resource has no tab of its own.
/// SVG uses the editor's text. Raster files use their original bytes.
/// Request no lines from older machines that ignore the image option.
pub async fn inline_image<F: Future<Output = Result<Value>>>(path: &str, request: impl FnMut(Value) -> F) -> Result<Vec<u8>> {
    if code_code_core::document::is_svg(std::path::Path::new(path)) {
        return Ok(read_text(path, request).await?.text.into_bytes());
    }
    anyhow::ensure!(code_code_core::document::is_image(std::path::Path::new(path)), "Expected a supported raster image");
    read_bytes(path, request).await
}

/// Keep each transfer bounded and use the same session and workspace throughout.
pub async fn read_text<F: Future<Output = Result<Value>>>(path: &str, mut request: impl FnMut(Value) -> F) -> Result<FileText> {
    let mut text = String::new();
    let mut lines = 0;
    let mut first = None;
    loop {
        let start = lines + 1;
        let args = json!({ "path": path, "start_line": start, "line_count": FILE_LINES });
        let page: FilePage = serde_json::from_value(request(args).await?)?;
        let metadata = (page.path, page.total_lines, page.unsaved, page.final_newline);
        anyhow::ensure!(first.get_or_insert_with(|| metadata.clone()) == &metadata, "File changed while loading. Open it again.");
        anyhow::ensure!(page.start_line == start && page.line_count == FILE_LINES.min(page.total_lines.saturating_sub(lines)), "Incomplete file response");
        // A page may end with a blank line. Use the reported count for the next offset.
        if lines > 0 {
            text.push('\n');
        }
        text.push_str(&page.text);
        lines += page.line_count;
        if lines == page.total_lines {
            if page.final_newline {
                text.push('\n');
            }
            return Ok(FileText { text, unsaved: page.unsaved });
        }
    }
}
