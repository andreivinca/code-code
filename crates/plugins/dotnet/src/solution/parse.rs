//! Helpers shared by the solution and project parsers.

use std::fs;
use std::path::{Path, PathBuf};

use quick_xml::XmlVersion;
use quick_xml::events::BytesStart;
use serde_json::Value;

/// Solution files always use `\`; make the path native and absolute.
pub(super) fn resolve(base: &Path, rel: &str) -> PathBuf {
    let native = rel.replace(['\\', '/'], std::path::MAIN_SEPARATOR_STR);
    let mut out = PathBuf::new();
    for part in base.join(native).components() {
        match part {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// The unescaped value of an element's attribute.
pub(super) fn attribute(element: &BytesStart, name: &str) -> Option<String> {
    element.attributes().flatten().find(|a| a.key.as_ref() == name).and_then(|a| a.normalized_value(XmlVersion::Implicit1_0).ok().map(|v| v.to_string()))
}

/// `line`, or nothing when the whole line is a `//` comment.
fn without_comment(line: &str) -> &str {
    if line.trim_start().starts_with("//") {
        ""
    } else {
        line
    }
}

pub(super) fn read_json_lenient(path: &Path) -> Option<Value> {
    let text = fs::read_to_string(path).ok()?;
    let text = text.trim_start_matches('\u{feff}');
    serde_json::from_str(text).ok().or_else(|| {
        // launchSettings.json may contain // comments.
        let stripped: String = text
            .lines()
            .map(without_comment)
            .collect::<Vec<_>>()
            .join("\n");
        serde_json::from_str(&stripped).ok()
    })
}
