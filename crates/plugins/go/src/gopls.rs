//! The Go language server: gopls, which `go install` builds on first use.

use std::path::{Path, PathBuf};

use crate::toolchain::{self, GoTool};

/// The gopls release to install.
const VERSION: &str = "v0.24.0";

/// gopls, as `go install` builds it.
const GOPLS: GoTool = GoTool { name: "gopls", package: "golang.org/x/tools/gopls", version: VERSION };

/// The gopls language server, when it has been installed.
pub fn find_gopls() -> Option<PathBuf> {
    toolchain::find(&GOPLS)
}

/// The gopls language server, installed first when it is not there. Blocks while
/// `go install` builds it, so call it off the UI thread.
pub fn ensure_gopls() -> anyhow::Result<PathBuf> {
    toolchain::ensure(&GOPLS, "the Go language server (gopls)")
}

/// The `languageId` of a file gopls reads.
pub fn language_id(path: &Path) -> Option<&'static str> {
    match path.file_name().and_then(|name| name.to_str()) {
        Some("go.mod") => Some("go.mod"),
        Some("go.work") => Some("go.work"),
        Some(name) if name.ends_with(".go") => Some("go"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_files_gopls_reads() {
        assert_eq!(language_id(Path::new("cmd/api/main.go")), Some("go"));
        assert_eq!(language_id(Path::new("go.mod")), Some("go.mod"));
        assert_eq!(language_id(Path::new("README.md")), None);
    }
}
