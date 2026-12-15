//! The artifacts agents publish: web pages a chat's thread makes for the user (a
//! diagram, a chart, a report), kept by version so a page open in a browser can follow
//! the newest one. Each is a single HTML page, named after its title within its thread:
//! `<root>/<thread>/<name>/<version>.html`, its title in `title.txt` beside them.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::{Context as _, bail};
use serde::Serialize;

/// The file of an artifact's folder that holds its title.
const TITLE_FILE: &str = "title.txt";

/// The artifacts of this machine, under one folder.
#[derive(Debug, Clone)]
pub struct Artifacts {
    root: PathBuf,
}

/// An artifact as it stands: its newest version.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Artifact {
    /// The chat thread that published it.
    pub thread: String,
    /// Its name within the thread, made from its first title.
    pub name: String,
    pub title: String,
    /// Its newest version, from 1.
    pub version: u32,
    /// When that version was published, in milliseconds since the Unix epoch.
    pub updated_at_ms: u64,
}

impl Artifacts {
    /// The artifacts kept under `root`.
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// This machine's: in code-code's config folder; `None` where the system has none.
    pub fn of_this_machine() -> Option<Self> {
        crate::paths::config_dir().map(|dir| Self::new(dir.join("artifacts")))
    }

    /// Publish `html` as the next version of the artifact of `thread` titled `title`,
    /// a new artifact the first time; its title becomes `title`.
    pub fn publish(&self, thread: &str, title: &str, html: &str) -> anyhow::Result<Artifact> {
        let name = name_of(title)?;
        let dir = self.folder(thread, &name)?;
        std::fs::create_dir_all(&dir).with_context(|| format!("Could not create {}", dir.display()))?;
        let version = versions(&dir)?.last().map_or(1, |newest| newest + 1);
        std::fs::write(dir.join(TITLE_FILE), title.trim())?;
        std::fs::write(dir.join(format!("{version}.html")), html)?;
        self.read(thread, &name)
    }

    /// The artifact `name` of `thread`, as its newest version stands.
    pub fn read(&self, thread: &str, name: &str) -> anyhow::Result<Artifact> {
        let dir = self.folder(thread, name)?;
        let Some(&version) = versions(&dir)?.last() else {
            bail!("Thread {thread} has no artifact {name}");
        };
        let title = std::fs::read_to_string(dir.join(TITLE_FILE)).unwrap_or_else(|_| name.to_string());
        let updated_at_ms = std::fs::metadata(dir.join(format!("{version}.html")))?
            .modified()?
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as u64);
        Ok(Artifact { thread: thread.to_string(), name: name.to_string(), title, version, updated_at_ms })
    }

    /// The page of version `version` of the artifact `name` of `thread`, its newest for
    /// `None`, with the artifact as it stands.
    pub fn page(&self, thread: &str, name: &str, version: Option<u32>) -> anyhow::Result<(Artifact, String)> {
        let artifact = self.read(thread, name)?;
        let version = version.unwrap_or(artifact.version);
        let file = self.folder(thread, name)?.join(format!("{version}.html"));
        let html = std::fs::read_to_string(&file).with_context(|| format!("The artifact {name} of thread {thread} has no version {version}"))?;
        Ok((artifact, html))
    }

    /// The artifacts of `thread`, or of every thread for `None`, newest first.
    pub fn list(&self, thread: Option<&str>) -> anyhow::Result<Vec<Artifact>> {
        let threads = match thread {
            Some(thread) => vec![checked(thread, "thread")?.to_string()],
            None => folder_names(&self.root),
        };
        let mut artifacts: Vec<Artifact> = threads
            .iter()
            .flat_map(|thread| folder_names(&self.root.join(thread)).into_iter().map(move |name| (thread, name)))
            .filter_map(|(thread, name)| self.read(thread, &name).ok())
            .collect();
        artifacts.sort_by_key(|artifact| std::cmp::Reverse(artifact.updated_at_ms));
        Ok(artifacts)
    }

    /// The folder of the artifact `name` of `thread`, both checked to be names, not paths.
    fn folder(&self, thread: &str, name: &str) -> anyhow::Result<PathBuf> {
        Ok(self.root.join(checked(thread, "thread")?).join(checked(name, "name")?))
    }
}

/// The name of an artifact titled `title`: its letters and digits in lowercase, the
/// rest turned into single dashes.
pub fn name_of(title: &str) -> anyhow::Result<String> {
    let mut name = String::new();
    for c in title.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            name.push(c);
        } else if !name.is_empty() && !name.ends_with('-') {
            name.push('-');
        }
    }
    let name = name.trim_end_matches('-').to_string();
    if name.is_empty() {
        bail!("An artifact's title needs a letter or a digit: {title:?}");
    }
    Ok(name)
}

/// `value`, the `what` of an artifact, when it is a plain name (letters, digits, `-`
/// and `_`) that can't reach outside the artifacts' folder.
fn checked<'a>(value: &'a str, what: &str) -> anyhow::Result<&'a str> {
    if value.is_empty() || !value.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        bail!("Not an artifact's {what}: {value:?}");
    }
    Ok(value)
}

/// The versions kept in an artifact's folder `dir`, oldest first; none when it isn't there.
fn versions(dir: &Path) -> anyhow::Result<Vec<u32>> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(Vec::new());
    };
    let mut versions: Vec<u32> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.strip_suffix(".html")?.parse().ok())
        .collect();
    versions.sort_unstable();
    Ok(versions)
}

/// The names of the folders in `dir`; none when it isn't there.
fn folder_names(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries.flatten().filter(|entry| entry.path().is_dir()).filter_map(|entry| entry.file_name().into_string().ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::{Artifacts, name_of};

    #[test]
    fn a_title_names_its_artifact() {
        assert_eq!(name_of("Schema diagram (v2)").unwrap(), "schema-diagram-v2");
        assert_eq!(name_of("  Ședințe & note ").unwrap(), "edin-e-note");
        assert!(name_of("!!!").is_err());
    }

    #[test]
    fn each_publish_is_a_new_version_of_the_same_artifact() {
        let root = std::env::temp_dir().join(format!("code-code-artifacts-{}", std::process::id()));
        let artifacts = Artifacts::new(root.clone());
        let first = artifacts.publish("t1", "Schema diagram", "<p>one</p>").unwrap();
        assert_eq!((first.name.as_str(), first.version), ("schema-diagram", 1));
        let second = artifacts.publish("t1", "Schema Diagram", "<p>two</p>").unwrap();
        assert_eq!((second.version, second.title.as_str()), (2, "Schema Diagram"));
        assert_eq!(artifacts.page("t1", "schema-diagram", None).unwrap().1, "<p>two</p>");
        assert_eq!(artifacts.page("t1", "schema-diagram", Some(1)).unwrap().1, "<p>one</p>");
        artifacts.publish("t2", "Report", "<p>r</p>").unwrap();
        assert_eq!(artifacts.list(Some("t1")).unwrap().len(), 1);
        assert_eq!(artifacts.list(None).unwrap().len(), 2);
        assert!(artifacts.read("..", "schema-diagram").is_err());
        assert!(artifacts.read("t1", "../t2").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
