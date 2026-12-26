//! The images a reply's Markdown shows. code-code's own, not Agentloft's.

/// An image in a Markdown text, `![alt](src)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarkdownImage<'a> {
    pub alt: &'a str,
    pub src: &'a str,
    /// How many bytes of the text it takes.
    pub len: usize,
}

impl<'a> MarkdownImage<'a> {
    /// The image `text` starts with.
    pub fn at_start(text: &'a str) -> Option<Self> {
        let rest = text.strip_prefix("![")?;
        let (alt, rest) = rest.split_once("](")?;
        let (target, _) = rest.split_once(')')?;
        let src = target.split_whitespace().next()?;
        let len = "![](".len() + alt.len() + target.len() + ")".len();
        (!alt.contains(']')).then_some(Self { alt, src, len })
    }
}

/// The path of the file an image's `src` names, on the machine its agent runs on and maybe
/// relative to the folder it works in; `None` for a web address or the image's own data.
pub fn image_file(src: &str) -> Option<&str> {
    let path = src.strip_prefix("file://").unwrap_or(src);
    (!path.contains("://") && !path.starts_with("data:")).then_some(path)
}

/// Whether `line` opens or closes a block of code.
pub fn is_code_fence(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("```") || line.starts_with("~~~")
}

/// The images `text` shows, in order: those in code are only text.
pub fn markdown_images(text: &str) -> Vec<MarkdownImage<'_>> {
    let mut images = Vec::new();
    if !text.contains("![") {
        return images;
    }
    let mut in_fence = false;
    for line in text.lines() {
        if is_code_fence(line) {
            in_fence = !in_fence;
        } else if !in_fence {
            images.extend(images_of_line(line));
        }
    }
    images
}

fn images_of_line(line: &str) -> Vec<MarkdownImage<'_>> {
    let mut images = Vec::new();
    let mut in_code = false;
    let mut rest = line;
    while let Some(next) = rest.chars().next() {
        let image = MarkdownImage::at_start(rest).filter(|_| !in_code);
        in_code ^= next == '`';
        rest = &rest[image.map_or(next.len_utf8(), |image| image.len)..];
        images.extend(image);
    }
    images
}

#[cfg(test)]
mod tests {
    use super::{image_file, markdown_images};

    fn shown(text: &str) -> Vec<(&str, &str)> {
        markdown_images(text).into_iter().map(|image| (image.alt, image.src)).collect()
    }

    #[test]
    fn a_text_s_images_are_found_in_order() {
        let text = "Before ![Old](/tmp/a.png) și after:\n\n- ![New look](b.png \"title\")![](c.png)";
        assert_eq!(shown(text), [("Old", "/tmp/a.png"), ("New look", "b.png"), ("", "c.png")]);
    }

    #[test]
    fn an_image_in_code_or_not_written_whole_is_text() {
        assert!(shown("`![x](a.png)`\n```\n![x](a.png)\n```\n![x](a.p").is_empty());
        assert!(shown("![x]()").is_empty());
    }

    #[test]
    fn only_a_file_s_image_has_a_path() {
        assert_eq!(image_file("file:///tmp/a.png"), Some("/tmp/a.png"));
        assert_eq!(image_file("shots/a.png"), Some("shots/a.png"));
        assert_eq!(image_file("https://x.dev/a.png"), None);
        assert_eq!(image_file("data:image/png;base64,AA"), None);
    }
}
