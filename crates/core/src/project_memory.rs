//! The memory the agents of a project share, whatever harness each runs on and whichever
//! thread or worktree it works in: notes on what the code does not say (a decision and why,
//! a constraint, a trap), one Markdown file per project in code-code's folder of the user's
//! config, which the user reads and edits too. Each note is a `## title` and the text
//! under it.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, ensure};
use serde::Serialize;
use sha2::{Digest as _, Sha256};

use crate::paths;
use crate::state::path_key;

/// What starts the title of a note in the file.
const TITLE: &str = "## ";

/// The most characters of a note's first line its index gives.
const INDEXED_LINE: usize = 160;

/// The memory of a project.
#[derive(Clone, Debug)]
pub struct ProjectMemory {
    file: PathBuf,
    /// The project it is of, for the person who opens the file.
    project: PathBuf,
}

/// What an agent or the user wrote down.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Note {
    pub title: String,
    pub text: String,
}

impl ProjectMemory {
    /// This machine's memory of the project at `project`, as the list holds it; fails where
    /// the system has no config folder.
    pub fn of(project: &Path) -> anyhow::Result<Self> {
        let dir = paths::config_dir().context("This system has no config folder to keep a project's memory in")?;
        Ok(Self::under(&dir.join("project-memory"), project))
    }

    /// The memory of the project at `project`, kept in the folder `root`.
    pub fn under(root: &Path, project: &Path) -> Self {
        let digest = Sha256::digest(path_key(project).as_bytes());
        let id: String = digest.iter().take(6).map(|byte| format!("{byte:02x}")).collect();
        let name = project.file_stem().map_or_else(|| "project".into(), |name| name.to_string_lossy());
        Self { file: root.join(format!("{name}-{id}.md")), project: project.to_path_buf() }
    }

    /// The file, which is there once a note was kept or it was opened.
    pub fn file(&self) -> &Path {
        &self.file
    }

    /// Its notes, in the order they were first kept; none when there is no file.
    pub fn notes(&self) -> anyhow::Result<Vec<Note>> {
        Ok(self.read()?.1)
    }

    /// Keep `text` under `title`, in place of what was there; whether the note is new.
    pub fn save(&self, title: &str, text: &str) -> anyhow::Result<bool> {
        let (title, text) = (title.trim(), text.trim());
        ensure!(!title.is_empty() && !title.contains(['\n', '\r']), "A note's title is one line");
        ensure!(!text.is_empty(), "A note says something; delete it to forget it");
        ensure!(!text.lines().any(|line| line.starts_with(TITLE)), "A line of a note starts with `{TITLE}`, which starts another note: use `### ` for its headings");
        let (intro, mut notes) = self.read()?;
        let note = Note { title: title.to_string(), text: text.to_string() };
        let kept = notes.iter_mut().find(|kept| kept.title == title);
        let is_new = kept.is_none();
        match kept {
            Some(kept) => *kept = note,
            None => notes.push(note),
        }
        self.write(&intro, &notes)?;
        Ok(is_new)
    }

    /// Forget the note `title`.
    pub fn delete(&self, title: &str) -> anyhow::Result<()> {
        let (intro, mut notes) = self.read()?;
        let before = notes.len();
        notes.retain(|note| note.title != title.trim());
        ensure!(notes.len() < before, "The project's memory has no note \"{title}\"");
        self.write(&intro, &notes)
    }

    /// The file's path, written first with what it is for when there is none.
    pub fn ensure(&self) -> anyhow::Result<PathBuf> {
        if !self.file.exists() {
            self.write(&self.first_intro(), &[])?;
        }
        Ok(self.file.clone())
    }

    /// What comes before the first note, and the notes.
    fn read(&self) -> anyhow::Result<(String, Vec<Note>)> {
        match std::fs::read_to_string(&self.file) {
            Ok(text) => Ok(parsed(&text)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok((self.first_intro(), Vec::new())),
            Err(error) => Err(error).with_context(|| format!("Could not read {}", self.file.display())),
        }
    }

    fn write(&self, intro: &str, notes: &[Note]) -> anyhow::Result<()> {
        let mut text = format!("{}\n", intro.trim());
        for note in notes {
            text.push_str(&format!("\n{TITLE}{}\n\n{}\n", note.title, note.text));
        }
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("Could not create {}", dir.display()))?;
        }
        code_code_storage::write_private(&self.file, text.as_bytes()).with_context(|| format!("Could not write {}", self.file.display()))
    }

    fn first_intro(&self) -> String {
        format!(
            "# Memory of {}\n\nWhat this project's agents noted for each other, in any thread. Edit it as you like: each `{}title` starts a note.",
            self.project.display(),
            TITLE
        )
    }
}

impl Note {
    /// The note in one line, as the index of a project's memory gives it: its title and
    /// the start of its text.
    pub fn indexed(&self) -> String {
        let first = self.text.lines().find(|line| !line.trim().is_empty()).unwrap_or_default().trim();
        match first.char_indices().nth(INDEXED_LINE) {
            Some((end, _)) => format!("{}: {}…", self.title, &first[..end]),
            None => format!("{}: {first}", self.title),
        }
    }
}

/// What comes before the first note of a file holding `text`, and its notes.
fn parsed(text: &str) -> (String, Vec<Note>) {
    let mut intro = String::new();
    let mut notes: Vec<Note> = Vec::new();
    for line in text.lines() {
        if let Some(title) = line.strip_prefix(TITLE) {
            notes.push(Note { title: title.trim().to_string(), text: String::new() });
            continue;
        }
        let part = notes.last_mut().map_or(&mut intro, |note| &mut note.text);
        part.push_str(line);
        part.push('\n');
    }
    for note in &mut notes {
        note.text = note.text.trim().to_string();
    }
    (intro, notes)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{Note, ProjectMemory};
    use crate::testing::Scratch;

    fn note(title: &str, text: &str) -> Note {
        Note { title: title.into(), text: text.into() }
    }

    #[test]
    fn notes_are_kept_replaced_and_forgotten_by_title() {
        let scratch = Scratch::new("project-memory");
        let memory = ProjectMemory::under(&scratch.0, Path::new("/src/app"));
        assert_eq!(memory.notes().unwrap(), []);
        assert!(memory.save("Tests", "Run them with --workspace.\n\n### Why\n# is fine").unwrap());
        assert!(memory.save(" Port ", "47811 is taken.").unwrap());
        assert!(!memory.save("Tests", "Run them all.").unwrap());
        assert_eq!(memory.notes().unwrap(), [note("Tests", "Run them all."), note("Port", "47811 is taken.")]);
        memory.delete("Tests").unwrap();
        assert!(memory.delete("Tests").is_err());
        assert_eq!(memory.notes().unwrap(), [note("Port", "47811 is taken.")]);
        assert_eq!(ProjectMemory::under(&scratch.0, Path::new("/src/other/app")).notes().unwrap(), [], "another project of the same name has its own");
    }

    #[test]
    fn a_note_that_would_split_or_say_nothing_is_refused() {
        let scratch = Scratch::new("project-memory-refused");
        let memory = ProjectMemory::under(&scratch.0, Path::new("/src/app"));
        for (title, text) in [("", "text"), ("two\nlines", "text"), ("title", " \n"), ("title", "text\n## Another\n")] {
            assert!(memory.save(title, text).is_err(), "{title:?} {text:?}");
        }
        assert!(!memory.file().exists());
    }

    #[test]
    fn what_the_user_writes_in_the_file_stays() {
        let scratch = Scratch::new("project-memory-edited");
        let memory = ProjectMemory::under(&scratch.0, Path::new("/src/app"));
        let file = memory.ensure().unwrap();
        assert!(std::fs::read_to_string(&file).unwrap().starts_with("# Memory of /src/app\n"));
        std::fs::write(&file, "Mine.\n\n## By hand\n\nfirst\n\nsecond\n").unwrap();
        memory.save("By an agent", "third").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "Mine.\n\n## By hand\n\nfirst\n\nsecond\n\n## By an agent\n\nthird\n");
        assert_eq!(memory.ensure().unwrap(), file);
        assert_eq!(memory.notes().unwrap()[0].indexed(), "By hand: first");
        assert!(note("Long", &"ă".repeat(200)).indexed().ends_with('…'));
    }
}
