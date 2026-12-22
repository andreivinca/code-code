//! The problems the project's language server finds in the code as it is now,
//! before any build: what the server reports is kept per file, and agents read it
//! after a change to learn what the change broke. Lines and columns are
//! one-based, columns in characters.

use std::collections::HashSet;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use lsp_types::{DiagnosticSeverity, NumberOrString};
use serde_json::Value;

use super::ServerState;
use crate::language_server::{FileDiagnostics, LanguageServer, char_column};
use crate::paths::{relative_to, same_path};
use crate::runtime;
use crate::workspace::Workspace;

/// How long the server has said nothing of any file's problems before what it
/// said counts as all of it: a change in one file can change the problems of others.
const QUIET: Duration = Duration::from_millis(400);
/// How long the server gets to speak after it was handed a text or told of files
/// that changed. A server that finds the same problems as before may say nothing at all.
const UNCONFIRMED_AFTER: Duration = Duration::from_secs(2);

/// How long the changes have paused before a server that answers when asked is asked.
const ASKED_AFTER: Duration = Duration::from_millis(500);

/// How many files no document shows the server follows at most.
const FOLLOWED_AT_MOST: usize = 100;

/// How bad a problem is, the worst first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LiveSeverity {
    Error,
    Warning,
    Information,
    Hint,
}

/// A problem the language server finds in the code as it is now.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveDiagnostic {
    pub path: PathBuf,
    /// Where it starts.
    pub line: u32,
    pub column: u32,
    pub severity: LiveSeverity,
    /// The code the server names it by (`E0308`, `CS0103`), when it has one.
    pub code: Option<String>,
    pub message: String,
}

/// The problems the language server finds now, as agents read them.
pub struct LiveDiagnostics {
    /// The worst first, then by file and line.
    pub diagnostics: Vec<LiveDiagnostic>,
    /// The files whose text changed and of which the server has not spoken since:
    /// their problems are the ones of before the change.
    pub unconfirmed: Vec<PathBuf>,
}

impl Workspace {
    /// The server reported the problems of a file (`textDocument/publishDiagnostics`).
    /// A report that does not say which text it is of is taken to be of the text
    /// the server was last handed.
    pub(in crate::workspace) fn on_diagnostics_published(&mut self, params: &Value) {
        let Some(mut file) = FileDiagnostics::published(params) else {
            return;
        };
        let ServerState::Running { server, .. } = &self.code_intelligence else {
            return;
        };
        file.version = file.version.or(open_spelling(server, &file.path).and_then(|open| server.version(&open)));
        self.keep_diagnostics(vec![file]);
    }

    /// Keep what the server said of `files`, and tell the frontends when the
    /// counts of errors and warnings changed.
    fn keep_diagnostics(&mut self, files: Vec<FileDiagnostics>) {
        let before = self.live_diagnostic_counts();
        let ServerState::Running { diagnostics, .. } = &mut self.code_intelligence else {
            return;
        };
        for file in files {
            diagnostics.set(file);
        }
        if self.live_diagnostic_counts() != before {
            self.changed();
        }
    }

    /// The server no longer follows `path`: it is no longer asked about it, so what
    /// it answered is forgotten. What it reported of the file it takes back itself.
    pub(in crate::workspace) fn server_stopped_following(&mut self, path: &Path) {
        let before = self.live_diagnostic_counts();
        let ServerState::Running { diagnostics, .. } = &mut self.code_intelligence else {
            return;
        };
        diagnostics.forget_answer(path);
        if self.live_diagnostic_counts() != before {
            self.changed();
        }
    }

    /// The files the server was handed that no document shows follow the disk: a
    /// changed one is handed again, a removed one is closed, and so are the ones
    /// handed longest ago beyond [`FOLLOWED_AT_MOST`].
    pub(in crate::workspace) fn server_files_follow_disk(&mut self) {
        let Some(server) = self.code_intelligence.server() else {
            return;
        };
        for path in server.open_paths() {
            if self.file_buffer(&path).is_some() {
                continue;
            }
            match self.file_text(&path) {
                Ok((text, _)) => {
                    if server.set_text(&path, &text) {
                        server.saved(&path);
                    }
                }
                Err(_) => self.server_unfollows(&server, &path),
            }
        }
        let followed: Vec<PathBuf> = server.open_paths().into_iter().filter(|path| self.file_buffer(path).is_none()).collect();
        let beyond = followed.len().saturating_sub(FOLLOWED_AT_MOST);
        for path in &followed[..beyond] {
            self.server_unfollows(&server, path);
        }
    }

    /// The server stops following `path`, a file no document shows.
    fn server_unfollows(&mut self, server: &LanguageServer, path: &Path) {
        server.close(path);
        self.server_stopped_following(path);
    }

    /// How many errors and warnings the language server finds now, in the files it
    /// spoke of.
    pub fn live_diagnostic_counts(&self) -> (usize, usize) {
        let ServerState::Running { diagnostics, .. } = &self.code_intelligence else {
            return (0, 0);
        };
        let severities = || diagnostics.files().flat_map(|file| &file.diagnostics).map(|diagnostic| severity_of(diagnostic.severity));
        (severities().filter(|s| *s == LiveSeverity::Error).count(), severities().filter(|s| *s == LiveSeverity::Warning).count())
    }

    /// What the server finds may have changed. One that answers when asked, and
    /// reports nothing by itself, is asked about the files it follows once the
    /// changes have paused for [`ASKED_AFTER`], as an editor does.
    pub(in crate::workspace) fn ask_diagnostics_soon(&mut self) {
        if !self.code_intelligence.server().is_some_and(|server| server.answers_diagnostics()) {
            return;
        }
        self.diagnostics_asked += 1;
        let asked = self.diagnostics_asked;
        let this = self.this.clone();
        runtime::spawn(async move {
            runtime::sleep(ASKED_AFTER).await;
            let Ok(Some(answers)) = this.update(|this| (this.diagnostics_asked == asked).then(|| this.ask_diagnostics(None))) else {
                return;
            };
            let answered = answers.await;
            let _ = this.update(|this| this.keep_diagnostics(answered));
        })
        .detach();
    }

    /// Ask a server that answers when asked about the files it follows in `scope`;
    /// the future resolves to its answers. Another server is asked nothing.
    fn ask_diagnostics(&self, scope: Option<&Path>) -> impl Future<Output = Vec<FileDiagnostics>> + use<> {
        let server = self.code_intelligence.server().filter(|server| server.answers_diagnostics());
        let asked: Vec<PathBuf> = server.iter().flat_map(|server| server.open_paths()).filter(|path| in_scope(path, scope)).collect();
        // Every request goes out before the first answer is awaited, so the server works on them together.
        let requests: Vec<_> = server.iter().flat_map(|server| asked.iter().map(|path| (server.version(path), server.pull_diagnostics(path), path.clone()))).collect();
        async move {
            let mut answered = Vec::with_capacity(requests.len());
            for (version, request, path) in requests {
                if let Ok(diagnostics) = request.await {
                    answered.push(FileDiagnostics { path, answered: true, version, diagnostics });
                }
            }
            answered
        }
    }

    /// For agents: bring the server up to date before its problems are read. The
    /// documents in `scope` (a file, a folder, or everything) and the files the
    /// server was handed before follow the disk, the file `scope` names is handed to
    /// it when no document shows it, and a server that answers when asked is asked
    /// about the files it follows in `scope`.
    /// The future resolves to its answers, for [`Workspace::live_diagnostics_answered`].
    pub fn refresh_live_diagnostics(&mut self, scope: Option<&Path>) -> anyhow::Result<impl Future<Output = Vec<FileDiagnostics>> + use<>> {
        let server = self.running_server()?;
        let documents: HashSet<PathBuf> = self.docs.iter().map(|doc| doc.path.clone()).filter(|path| in_scope(path, scope)).collect();
        self.reload_changed_docs(false, &documents);
        if let Some(file) = scope.filter(|path| path.is_file()) {
            anyhow::ensure!(self.has_code_intelligence(file), "The language server does not read {}", file.display());
            if open_spelling(&server, file).is_none() {
                let (text, _) = self.file_text(file)?;
                server.set_text(file, &text);
            }
        }
        self.server_files_follow_disk();
        Ok(self.ask_diagnostics(scope))
    }

    /// Keep what the server answered when [`Workspace::refresh_live_diagnostics`] asked it.
    pub fn live_diagnostics_answered(&mut self, files: Vec<FileDiagnostics>) {
        self.keep_diagnostics(files);
    }

    /// Whether the problems the server told of in `scope` are all it has to say for
    /// now: no change of the disk is on its way to it, it has loaded the project,
    /// reports no work, has spoken since it was last handed anything (or was given
    /// the time to, counted from its last word or work) and has been quiet since. Also when it failed or does not run:
    /// there is nothing to wait for.
    pub fn live_diagnostics_settled(&self, scope: Option<&Path>) -> bool {
        let ServerState::Running { server, loaded, work, worked, diagnostics } = &self.code_intelligence else {
            return !matches!(self.code_intelligence, ServerState::Starting);
        };
        if self.disk_changes_pending() || !loaded || !work.is_empty() {
            return false;
        }
        let (told, handed) = (diagnostics.last_told(), server.last_handed());
        let quiet_for = |since: Option<Instant>| since.map_or(Duration::MAX, |since| since.elapsed());
        match handed > told || !self.unconfirmed_files(scope).is_empty() {
            true => quiet_for(handed.max(told).max(*worked)) >= UNCONFIRMED_AFTER,
            false => quiet_for(told) >= QUIET,
        }
    }

    /// For agents: the problems the language server finds now in `scope` (a file, a
    /// folder, or everything), as it last told them.
    pub fn live_diagnostics(&self, scope: Option<&Path>) -> LiveDiagnostics {
        let ServerState::Running { diagnostics, .. } = &self.code_intelligence else {
            return LiveDiagnostics { diagnostics: Vec::new(), unconfirmed: Vec::new() };
        };
        let mut found = Vec::new();
        for file in diagnostics.files().filter(|file| !file.diagnostics.is_empty() && in_scope(&file.path, scope)) {
            let text = self.file_text(&file.path).map(|(text, _)| text).unwrap_or_default();
            let lines: Vec<&str> = text.split('\n').collect();
            found.extend(file.diagnostics.iter().map(|diagnostic| {
                let start = diagnostic.range.start;
                let line = lines.get(start.line as usize).copied().unwrap_or_default();
                LiveDiagnostic {
                    path: file.path.clone(),
                    line: start.line + 1,
                    column: char_column(line, start.character) + 1,
                    severity: severity_of(diagnostic.severity),
                    code: diagnostic.code.as_ref().map(code_text),
                    message: diagnostic.message.trim().to_string(),
                }
            }));
        }
        found.sort_by(|a, b| (a.severity, &a.path, a.line, a.column).cmp(&(b.severity, &b.path, b.line, b.column)));
        LiveDiagnostics { diagnostics: found, unconfirmed: self.unconfirmed_files(scope) }
    }

    /// The files of `scope` the server was handed a text of and has not spoken of since.
    fn unconfirmed_files(&self, scope: Option<&Path>) -> Vec<PathBuf> {
        let ServerState::Running { server, diagnostics, .. } = &self.code_intelligence else {
            return Vec::new();
        };
        let mut unconfirmed: Vec<PathBuf> = server
            .open_paths()
            .into_iter()
            .filter(|path| in_scope(path, scope))
            .filter(|path| server.version(path).is_some_and(|version| !diagnostics.covers(path, version)))
            .collect();
        unconfirmed.sort();
        unconfirmed
    }
}

/// `path` as the server has it open, however it is spelled here; `None` for a file
/// that is not open with it.
pub(in crate::workspace) fn open_spelling(server: &LanguageServer, path: &Path) -> Option<PathBuf> {
    server.open_paths().into_iter().find(|open| same_path(open, path))
}

/// Whether `path` is the file `scope` names or in the folder it names; everything
/// is in no scope.
fn in_scope(path: &Path, scope: Option<&Path>) -> bool {
    scope.is_none_or(|scope| relative_to(path, scope).is_some())
}

/// The severity of a problem; one the server gives none is an error.
fn severity_of(severity: Option<DiagnosticSeverity>) -> LiveSeverity {
    match severity {
        Some(DiagnosticSeverity::WARNING) => LiveSeverity::Warning,
        Some(DiagnosticSeverity::INFORMATION) => LiveSeverity::Information,
        Some(DiagnosticSeverity::HINT) => LiveSeverity::Hint,
        _ => LiveSeverity::Error,
    }
}

fn code_text(code: &NumberOrString) -> String {
    match code {
        NumberOrString::Number(number) => number.to_string(),
        NumberOrString::String(text) => text.clone(),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use lsp_types::{DiagnosticSeverity, NumberOrString};

    use super::{LiveSeverity, code_text, in_scope, severity_of};

    #[test]
    fn a_scope_is_a_file_a_folder_or_everything() {
        let file = Path::new("/work/app/src/main.rs");
        assert!(in_scope(file, None));
        assert!(in_scope(file, Some(file)));
        assert!(in_scope(file, Some(Path::new("/work/app/src"))));
        assert!(!in_scope(file, Some(Path::new("/work/app/tests"))));
        assert!(!in_scope(file, Some(Path::new("/work/app/src/lib.rs"))));
    }

    #[test]
    fn errors_come_first_and_a_problem_without_severity_is_one() {
        assert_eq!(severity_of(None), LiveSeverity::Error);
        assert_eq!(severity_of(Some(DiagnosticSeverity::HINT)), LiveSeverity::Hint);
        assert!(LiveSeverity::Error < LiveSeverity::Warning);
        assert!(LiveSeverity::Warning < LiveSeverity::Information);
        assert!(LiveSeverity::Information < LiveSeverity::Hint);
    }

    #[test]
    fn codes_read_as_text() {
        assert_eq!(code_text(&NumberOrString::Number(2322)), "2322");
        assert_eq!(code_text(&NumberOrString::String("E0308".into())), "E0308");
    }
}
