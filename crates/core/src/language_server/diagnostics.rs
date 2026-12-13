//! The problems a language server finds in the code as it is now (errors, warnings,
//! hints), file by file: those it reports by itself (`textDocument/publishDiagnostics`)
//! and those it answers when asked (`textDocument/diagnostic`).

use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Instant;

use lsp_types::Diagnostic;
use serde_json::{Value, json};

use super::positions::{path_from_uri, uri_from_path};
use super::server::LanguageServer;
use crate::paths::same_path;

/// The method of the notification a server reports a file's problems with.
pub const PUBLISH_DIAGNOSTICS: &str = "textDocument/publishDiagnostics";

/// The problems of one file, as the server last said them in one of its two ways.
#[derive(Debug, PartialEq)]
pub struct FileDiagnostics {
    pub path: PathBuf,
    /// Whether the server answered them when asked, rather than reported them by
    /// itself. A server can do both, for different problems: rust-analyzer answers
    /// its own and reports `cargo check`'s.
    pub answered: bool,
    /// The version of the file's text they are of, for a file the server was
    /// handed; `None` when nobody said.
    pub version: Option<i32>,
    pub diagnostics: Vec<Diagnostic>,
}

impl FileDiagnostics {
    /// What a `textDocument/publishDiagnostics` notification with `params` says;
    /// `None` when it names no file.
    pub fn published(params: &Value) -> Option<Self> {
        let uri = params["uri"].as_str()?.parse().ok()?;
        Some(Self {
            path: path_from_uri(&uri)?,
            answered: false,
            version: params["version"].as_i64().map(|version| version as i32),
            diagnostics: diagnostics_of(&params["diagnostics"]),
        })
    }
}

/// The problems the server has told of, with when it last spoke: for each file,
/// what it last reported and what it last answered.
#[derive(Default)]
pub struct Diagnostics {
    files: Vec<FileDiagnostics>,
    /// When the server last said anything of a file's problems.
    last_told: Option<Instant>,
}

impl Diagnostics {
    /// The server said the problems of a file: they replace what it said of it
    /// before in the same way.
    pub fn set(&mut self, file: FileDiagnostics) {
        self.last_told = Some(Instant::now());
        match self.files.iter_mut().find(|known| known.answered == file.answered && same_path(&known.path, &file.path)) {
            Some(known) => *known = file,
            None => self.files.push(file),
        }
    }

    /// Forget what the server answered of `path`: it is no longer asked about that
    /// file. What it reports of a file it takes back itself.
    pub fn forget_answer(&mut self, path: &Path) {
        self.files.retain(|known| !(known.answered && same_path(&known.path, path)));
    }

    /// What the server said of each file, those without problems too; a file it
    /// both reported and answered of comes twice.
    pub fn files(&self) -> impl Iterator<Item = &FileDiagnostics> {
        self.files.iter()
    }

    /// Whether what the server said of `path` is of the text at `version` or later.
    pub fn covers(&self, path: &Path, version: i32) -> bool {
        self.files.iter().any(|known| same_path(&known.path, path) && known.version.is_some_and(|told| told >= version))
    }

    /// When the server last said anything of a file's problems.
    pub fn last_told(&self) -> Option<Instant> {
        self.last_told
    }
}

impl LanguageServer {
    /// The problems of `path` as the server finds them when asked, for a server
    /// that answers that (see [`LanguageServer::answers_diagnostics`]).
    pub fn pull_diagnostics(&self, path: &Path) -> impl Future<Output = anyhow::Result<Vec<Diagnostic>>> + use<> {
        let request = uri_from_path(path).map(|uri| {
            let params = json!({ "textDocument": { "uri": uri.as_str() } });
            self.client.request("textDocument/diagnostic", params)
        });
        async move { Ok(diagnostics_of(&request?.await?["items"])) }
    }
}

/// The diagnostics in `list`; those the IDE cannot read are left out.
fn diagnostics_of(list: &Value) -> Vec<Diagnostic> {
    list.as_array().into_iter().flatten().filter_map(|diagnostic| serde_json::from_value(diagnostic.clone()).ok()).collect()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;

    use super::{Diagnostics, FileDiagnostics, diagnostics_of};
    use crate::language_server::uri_from_path;

    fn published(path: &Path, version: Option<i32>, messages: &[&str]) -> FileDiagnostics {
        let range = json!({ "start": { "line": 2, "character": 4 }, "end": { "line": 2, "character": 9 } });
        let diagnostics: Vec<_> = messages.iter().map(|message| json!({ "range": range, "severity": 1, "message": message })).collect();
        let uri = uri_from_path(path).unwrap();
        FileDiagnostics::published(&json!({ "uri": uri.as_str(), "version": version, "diagnostics": diagnostics })).unwrap()
    }

    #[test]
    fn what_the_server_says_of_a_file_replaces_what_it_said_before() {
        let path = std::env::temp_dir().join("main.rs");
        let mut diagnostics = Diagnostics::default();
        assert!(diagnostics.last_told().is_none());
        diagnostics.set(published(&path, Some(1), &["mismatched types", "unused variable"]));
        diagnostics.set(published(&path, Some(2), &["mismatched types"]));
        let files: Vec<_> = diagnostics.files().collect();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].diagnostics[0].message, "mismatched types");
        assert_eq!(files[0].diagnostics.len(), 1);
        assert!(diagnostics.last_told().is_some());
    }

    #[test]
    fn what_the_server_answers_stands_beside_what_it_reports() {
        let path = std::env::temp_dir().join("main.rs");
        let mut diagnostics = Diagnostics::default();
        diagnostics.set(published(&path, Some(1), &["cannot find value `q`"]));
        diagnostics.set(FileDiagnostics { answered: true, ..published(&path, Some(1), &[]) });
        let messages = |diagnostics: &Diagnostics| diagnostics.files().flat_map(|file| &file.diagnostics).map(|d| d.message.clone()).collect::<Vec<_>>();
        assert_eq!(messages(&diagnostics), ["cannot find value `q`"]);
        diagnostics.set(FileDiagnostics { answered: true, ..published(&path, Some(2), &["mismatched types"]) });
        assert_eq!(messages(&diagnostics), ["cannot find value `q`", "mismatched types"]);
        diagnostics.forget_answer(&path);
        assert_eq!(messages(&diagnostics), ["cannot find value `q`"]);
    }

    #[test]
    fn a_file_is_covered_from_the_version_the_server_spoke_of() {
        let (path, other) = (std::env::temp_dir().join("a.rs"), std::env::temp_dir().join("b.rs"));
        let mut diagnostics = Diagnostics::default();
        diagnostics.set(published(&path, Some(3), &[]));
        diagnostics.set(published(&other, None, &[]));
        assert!(diagnostics.covers(&path, 3));
        assert!(diagnostics.covers(&path, 2));
        assert!(!diagnostics.covers(&path, 4));
        assert!(!diagnostics.covers(&other, 1));
    }

    #[test]
    fn what_a_compiler_adds_to_a_diagnostic_does_not_make_it_unreadable() {
        let range = json!({ "start": { "line": 1, "character": 12 }, "end": { "line": 1, "character": 13 } });
        let diagnostic = json!({
            "range": range,
            "severity": 1,
            "code": "E0425",
            "codeDescription": { "href": "https://doc.rust-lang.org/error-index.html#E0425" },
            "source": "rustc",
            "message": "cannot find value `q` in this scope",
            "relatedInformation": [{ "location": { "uri": "file:///src/util.rs", "range": range }, "message": "a local variable with a similar name exists: `a`" }],
            "data": { "rendered": "error[E0425]" },
        });
        let read = diagnostics_of(&json!([diagnostic]));
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].message, "cannot find value `q` in this scope");
    }

    #[test]
    fn a_notification_without_a_file_and_unreadable_diagnostics_are_dropped() {
        assert!(FileDiagnostics::published(&json!({ "uri": "untitled:Untitled-1", "diagnostics": [] })).is_none());
        assert!(FileDiagnostics::published(&json!({ "diagnostics": [] })).is_none());
        assert!(diagnostics_of(&json!([{ "message": "no range" }])).is_empty());
        assert!(diagnostics_of(&json!(null)).is_empty());
    }
}
