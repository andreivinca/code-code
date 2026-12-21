// Adapted from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf: crates/loft-ui/src/host.rs.
//! GPUI image data for documents, Markdown pictures and chat attachments.

use std::path::Path;

use gpui_kit::{Image, ImageFormat};

/// Make a GPUI image without decoding it on the UI thread.
pub fn file_image(path: &Path, bytes: Vec<u8>) -> gpui_kit::Result<Image> {
    let format = image_format(path, &bytes).ok_or_else(|| std::io::Error::other("Unknown image format"))?;
    Ok(Image::from_bytes(format, bytes))
}

/// An image's format from its first bytes, else from its file name.
pub fn image_format(path: &Path, bytes: &[u8]) -> Option<ImageFormat> {
    use ImageFormat as F;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    Some(match bytes {
        [0x89, b'P', b'N', b'G', ..] => F::Png,
        [0xff, 0xd8, 0xff, ..] => F::Jpeg,
        [b'G', b'I', b'F', b'8', ..] => F::Gif,
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => F::Webp,
        [b'B', b'M', ..] => F::Bmp,
        [0, 0, 1, 0, ..] => F::Ico,
        _ => match ext.as_deref() {
            Some("svg") => F::Svg,
            Some("png") => F::Png,
            Some("jpg" | "jpeg") => F::Jpeg,
            Some("gif") => F::Gif,
            Some("webp") => F::Webp,
            Some("bmp") => F::Bmp,
            Some("ico") => F::Ico,
            Some("tif" | "tiff") => F::Tiff,
            _ if bytes
                .iter()
                .take(256)
                .skip_while(|b| b.is_ascii_whitespace())
                .take(5)
                .eq(b"<svg ".iter())
                || bytes.starts_with(b"<?xml") =>
            {
                F::Svg
            }
            _ => return None,
        },
    })
}
