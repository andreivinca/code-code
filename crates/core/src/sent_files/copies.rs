//! The copies a test machine makes of the checkouts it is sent: a folder for each, kept from a
//! run to the next with what its builds left in it, so that the next one builds only what
//! changed. What files hold is kept once, by its hash, whatever checkout it came with.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{ErrorKind, Write as _};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use anyhow::Context as _;
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

use super::{Content, FileList, Piece, SentFile, hash_of, stays_inside};
use crate::hex::hex;
use crate::paths;

/// Where what files hold is kept, each file named by its hash.
const CONTENTS: &str = "contents";
/// Where the copies are, each in a folder named by its key.
const COPIES: &str = "copies";
/// Where files are while they come.
const INCOMING: &str = "incoming";
/// The list a copy was made from, beside it.
const SENT: &str = "sent.json";

/// The checkouts this machine has copies of. Its work reads and writes many files: none of it
/// is for the engine's thread.
pub struct TestCopies {
    dir: PathBuf,
    /// The hashes of each offer whose files are to be copied yet. Held while files are written
    /// or deleted, so that none that is offered goes.
    offered: Mutex<Vec<(Uuid, HashSet<String>)>>,
}

/// A list of files offered to the machine, which keeps what they hold until it is dropped.
pub struct Offer {
    id: Uuid,
    list: FileList,
    copies: std::sync::Arc<TestCopies>,
}

/// The key of the copy of the checkout at `folder` of the code-code `owner` names.
pub fn copy_key(owner: &str, folder: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(owner.as_bytes());
    hasher.update([0]);
    hasher.update(folder.as_bytes());
    hex(&hasher.finalize())[..16].to_string()
}

impl TestCopies {
    /// The copies kept in the folder `dir`, which may not be there yet.
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, offered: Mutex::new(Vec::new()) }
    }

    /// Take the offer of the files of `list`: it, and the hashes of what the machine lacks.
    pub fn offer(self: &std::sync::Arc<Self>, list: FileList) -> anyhow::Result<(Offer, Vec<String>)> {
        check(&list)?;
        let hashes: HashSet<String> = list.contents().map(|(hash, _)| hash.to_string()).collect();
        let mut offered = self.lock();
        let missing = hashes.iter().filter(|hash| !self.content(hash).exists()).cloned().collect();
        let id = Uuid::new_v4();
        offered.push((id, hashes));
        Ok((Offer { id, list, copies: self.clone() }, missing))
    }

    /// The folder of the copy `key` of a checkout whose top folder is called `name`.
    pub fn folder(&self, key: &str, name: &str) -> PathBuf {
        self.dir.join(COPIES).join(key).join(name)
    }

    /// The key of the copy whose folder `path` is in.
    pub fn key_of(&self, path: &Path) -> Option<String> {
        let key = path.strip_prefix(paths::canonical_or_normalized(&self.dir.join(COPIES))).ok()?.components().next()?;
        Some(key.as_os_str().to_str()?.to_string())
    }

    /// Delete the copy `key`, with what its builds left in it, and what no other holds.
    pub fn delete(&self, key: &str) -> anyhow::Result<()> {
        let offered = self.lock();
        let dir = self.dir.join(COPIES).join(key);
        match fs::remove_dir_all(&dir) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error).with_context(|| format!("Could not delete {}", dir.display())),
            _ => {}
        }
        self.sweep(&offered)
    }

    fn lock(&self) -> MutexGuard<'_, Vec<(Uuid, HashSet<String>)>> {
        self.offered.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Where what the file of `hash` holds is kept.
    fn content(&self, hash: &str) -> PathBuf {
        self.dir.join(CONTENTS).join(hash)
    }

    /// Delete what no copy holds and none `offered` needs, and what came of offers that ended
    /// with their code-code.
    fn sweep(&self, offered: &[(Uuid, HashSet<String>)]) -> anyhow::Result<()> {
        let mut held: HashSet<String> = offered.iter().flat_map(|(_, hashes)| hashes.iter().cloned()).collect();
        for copy in entries(&self.dir.join(COPIES))? {
            held.extend(sent_to(&copy)?.contents().map(|(hash, _)| hash.to_string()));
        }
        for content in entries(&self.dir.join(CONTENTS))? {
            let is_held = content.file_name().and_then(|name| name.to_str()).is_some_and(|name| held.contains(name));
            if !is_held {
                fs::remove_file(&content).with_context(|| format!("Could not delete {}", content.display()))?;
            }
        }
        for incoming in entries(&self.dir.join(INCOMING))? {
            let is_offered = offered.iter().any(|(id, _)| incoming.ends_with(id.to_string()));
            if !is_offered {
                fs::remove_dir_all(&incoming).with_context(|| format!("Could not delete {}", incoming.display()))?;
            }
        }
        Ok(())
    }
}

impl Offer {
    /// Where the files it lacks are while they come.
    fn incoming(&self) -> PathBuf {
        self.copies.dir.join(INCOMING).join(self.id.to_string())
    }

    /// Keep `piece` of a file the machine lacks.
    pub fn keep(&self, piece: &Piece) -> anyhow::Result<()> {
        let Piece { hash, offset, bytes, last } = piece;
        anyhow::ensure!(self.list.contents().any(|(known, _)| known == hash), "A file was sent that is not in the list");
        let partial = self.incoming().join(hash);
        fs::create_dir_all(self.incoming())?;
        let mut file = File::options().create(true).append(true).open(&partial)?;
        if *offset == 0 {
            file.set_len(0)?;
        }
        anyhow::ensure!(file.metadata()?.len() == *offset, "A part of a file was lost on the way");
        file.write_all(bytes)?;
        drop(file);
        if !last {
            return Ok(());
        }
        anyhow::ensure!(hash_of(File::open(&partial)?)? == *hash, "A file changed on the way");
        fs::create_dir_all(self.copies.dir.join(CONTENTS))?;
        fs::rename(&partial, self.copies.content(hash))?;
        Ok(())
    }

    /// Make the copy `key` in its folder called `name` as the list says: files that are so
    /// already stay untouched, those an earlier list had and this one has not are deleted, and
    /// what came from no list (the output of builds) stays.
    pub fn copy_to(&self, key: &str, name: &str) -> anyhow::Result<()> {
        let offered = self.copies.lock();
        let (copy, folder) = (self.copies.dir.join(COPIES).join(key), self.copies.folder(key, name));
        fs::create_dir_all(&folder).with_context(|| format!("Could not make {}", folder.display()))?;
        let before = sent_to(&copy)?;
        let now: HashSet<&str> = self.list.files.iter().map(|file| file.path.as_str()).collect();
        let gone: Vec<SentFile> = before.files.into_iter().filter(|file| !now.contains(file.path.as_str())).collect();
        // Until all is done, the copy may hold files of both lists.
        let both = FileList { files: gone.iter().chain(&self.list.files).cloned().collect() };
        code_code_storage::save_json(&copy.join(SENT), &both)?;
        for file in &gone {
            delete(&folder, &file.path)?;
        }
        for file in &self.list.files {
            self.place(&folder, file).with_context(|| format!("Could not copy {}", file.path))?;
        }
        code_code_storage::save_json(&copy.join(SENT), &self.list)?;
        self.copies.sweep(&offered)
    }

    /// Have `file` in `folder` as the list says it is.
    fn place(&self, folder: &Path, file: &SentFile) -> anyhow::Result<()> {
        let path = clear_way(folder, &file.path)?;
        match &file.content {
            Content::Link { to } => {
                if fs::read_link(&path).is_ok_and(|now| now == Path::new(to)) {
                    return Ok(());
                }
                clear(&path)?;
                link(Path::new(to), &path)?;
            }
            Content::File { size, hash, executable } => {
                let is_there = fs::symlink_metadata(&path).is_ok_and(|now| now.is_file() && now.len() == *size);
                if !is_there || hash_of(File::open(&path)?)? != *hash {
                    clear(&path)?;
                    let mut content = File::open(self.copies.content(hash)).context("It was not sent")?;
                    std::io::copy(&mut content, &mut File::create(&path)?)?;
                }
                set_executable(&path, *executable)?;
            }
        }
        Ok(())
    }
}

impl Drop for Offer {
    fn drop(&mut self) {
        self.copies.lock().retain(|(id, _)| *id != self.id);
        let _ = fs::remove_dir_all(self.incoming());
    }
}

/// Fail for a list with a path that leaves the copy, or that a copy here cannot have.
fn check(list: &FileList) -> anyhow::Result<()> {
    let ignores_case = cfg!(any(windows, target_os = "macos"));
    let mut known = HashSet::new();
    for file in &list.files {
        let path = &file.path;
        let is_inside = !path.is_empty() && path.split('/').all(|name| {
            let mut components = Path::new(name).components();
            let is_name = matches!(components.next(), Some(Component::Normal(only)) if only == name) && components.next().is_none();
            is_name && !name.eq_ignore_ascii_case(".git")
        });
        anyhow::ensure!(is_inside, "{path} cannot be copied here");
        match &file.content {
            Content::Link { to } => anyhow::ensure!(stays_inside(path, to), "{path} leads out of the checkout"),
            Content::File { hash, .. } => anyhow::ensure!(hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()), "{path} has no hash"),
        }
        let spelled = match ignores_case {
            true => path.to_lowercase(),
            false => path.clone(),
        };
        anyhow::ensure!(known.insert(spelled), "The checkout has two files called {path}, which are one on this machine");
    }
    Ok(())
}

/// The list the copy in `copy` was made from; empty for one that is not made yet.
fn sent_to(copy: &Path) -> anyhow::Result<FileList> {
    match fs::read(copy.join(SENT)) {
        Ok(saved) => serde_json::from_slice(&saved).with_context(|| format!("Could not read {}", copy.join(SENT).display())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(FileList::default()),
        Err(error) => Err(error).with_context(|| format!("Could not read {}", copy.join(SENT).display())),
    }
}

/// What is in the folder `dir`; nothing when it is not there.
fn entries(dir: &Path) -> anyhow::Result<Vec<PathBuf>> {
    match fs::read_dir(dir) {
        Ok(entries) => entries.map(|entry| Ok(entry?.path())).collect(),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error).with_context(|| format!("Could not read {}", dir.display())),
    }
}

/// Where the file `path` of a list goes in `folder`, whose folders on the way are made: what
/// tests left in the place of one, such as a link out of the copy, goes.
fn clear_way(folder: &Path, path: &str) -> anyhow::Result<PathBuf> {
    let mut at = folder.to_path_buf();
    let mut names = path.split('/').peekable();
    while let Some(name) = names.next() {
        at.push(name);
        if names.peek().is_some() && !fs::symlink_metadata(&at).is_ok_and(|now| now.is_dir()) {
            clear(&at)?;
            fs::create_dir(&at)?;
        }
    }
    Ok(at)
}

/// Delete what is at `path`, whatever it is.
fn clear(path: &Path) -> anyhow::Result<()> {
    let Ok(now) = fs::symlink_metadata(path) else {
        return Ok(());
    };
    match now.is_dir() {
        true => fs::remove_dir_all(path)?,
        false => fs::remove_file(path)?,
    }
    Ok(())
}

/// Delete the file `path` of a list from `folder`, and the folders that leaves empty.
fn delete(folder: &Path, path: &str) -> anyhow::Result<()> {
    let mut at = folder.to_path_buf();
    for name in path.split('/') {
        if !fs::symlink_metadata(&at).is_ok_and(|now| now.is_dir()) {
            return Ok(());
        }
        at.push(name);
    }
    if fs::symlink_metadata(&at).is_ok_and(|now| !now.is_dir()) {
        fs::remove_file(&at).with_context(|| format!("Could not delete {path}"))?;
    }
    while at.pop() && at != folder && fs::remove_dir(&at).is_ok() {}
    Ok(())
}

#[cfg(unix)]
fn link(to: &Path, at: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(to, at)
}

#[cfg(windows)]
fn link(to: &Path, at: &Path) -> std::io::Result<()> {
    let leads_to_folder = at.parent().is_some_and(|folder| folder.join(to).is_dir());
    match leads_to_folder {
        true => std::os::windows::fs::symlink_dir(to, at),
        false => std::os::windows::fs::symlink_file(to, at),
    }
}

#[cfg(unix)]
fn set_executable(path: &Path, executable: bool) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    let mode = fs::metadata(path)?.permissions().mode();
    let wanted = match executable {
        true => mode | 0o111,
        false => mode & !0o111,
    };
    match mode == wanted {
        true => Ok(()),
        false => fs::set_permissions(path, fs::Permissions::from_mode(wanted)),
    }
}

#[cfg(windows)]
fn set_executable(_: &Path, _: bool) -> std::io::Result<()> {
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::Path;
    use std::sync::Arc;

    use super::{Content, FileList, Offer, Piece, SentFile, TestCopies, hash_of};

    fn file(path: &str, text: &str) -> SentFile {
        SentFile { path: path.into(), content: Content::File { size: text.len() as u64, hash: hash_of(text.as_bytes()).unwrap(), executable: false } }
    }

    fn piece(text: &str) -> Piece {
        Piece { hash: hash_of(text.as_bytes()).unwrap(), offset: 0, bytes: text.into(), last: true }
    }

    /// Offer `files` with these texts and send those the machine lacks: the offer, and how many
    /// those were.
    fn offered(copies: &Arc<TestCopies>, files: &[(&str, &str)]) -> (Offer, usize) {
        let list = FileList { files: files.iter().map(|(path, text)| file(path, text)).collect() };
        let (offer, missing) = copies.offer(list).unwrap();
        for (_, text) in files {
            let piece = piece(text);
            if missing.contains(&piece.hash) {
                offer.keep(&piece).unwrap();
            }
        }
        (offer, missing.len())
    }

    fn text(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    #[test]
    fn a_copy_follows_its_checkout_and_keeps_what_builds_left() {
        let dir = tempfile::tempdir().unwrap();
        let copies = Arc::new(TestCopies::new(dir.path().to_path_buf()));
        let (first, missing) = offered(&copies, &[("src/a", "one"), ("src/old/b", "same"), ("c", "same")]);
        assert_eq!(missing, 2);
        first.copy_to("key", "app").unwrap();
        drop(first);
        let app = copies.folder("key", "app");
        assert_eq!(text(&app.join("src/old/b")), "same");
        fs::create_dir(app.join("target")).unwrap();
        fs::write(app.join("target/built"), "built").unwrap();
        fs::write(app.join("c"), "left by a test").unwrap();
        let untouched = fs::metadata(app.join("src/a")).unwrap().modified().unwrap();

        let (second, missing) = offered(&copies, &[("src/a", "one"), ("c", "same"), ("d", "new")]);
        assert_eq!(missing, 1, "only what it lacks is sent");
        second.copy_to("key", "app").unwrap();
        drop(second);
        assert!(!app.join("src/old").exists());
        assert_eq!((text(&app.join("c")), text(&app.join("d")), text(&app.join("target/built"))), ("same".into(), "new".into(), "built".into()));
        assert_eq!(fs::metadata(app.join("src/a")).unwrap().modified().unwrap(), untouched);

        copies.delete("key").unwrap();
        assert!(!app.exists());
        assert_eq!(fs::read_dir(dir.path().join("contents")).unwrap().count(), 0);
    }

    #[test]
    fn what_a_waiting_offer_needs_outlives_the_copies_it_came_with() {
        let dir = tempfile::tempdir().unwrap();
        let copies = Arc::new(TestCopies::new(dir.path().to_path_buf()));
        let (first, _) = offered(&copies, &[("a", "one")]);
        first.copy_to("first", "app").unwrap();
        let (waiting, missing) = offered(&copies, &[("a", "one")]);
        assert_eq!(missing, 0);
        drop(first);
        copies.delete("first").unwrap();
        waiting.copy_to("second", "app").unwrap();
        assert_eq!(text(&copies.folder("second", "app").join("a")), "one");
    }

    #[test]
    fn nothing_is_written_out_of_a_copy() {
        let (dir, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let copies = Arc::new(TestCopies::new(dir.path().to_path_buf()));
        for path in ["../a", "/a", "a//b", "a/../../b", ".git/config", ""] {
            assert!(copies.offer(FileList { files: vec![file(path, "x")] }).is_err(), "{path} was taken");
        }
        let out = SentFile { path: "a".into(), content: Content::Link { to: "../..".into() } };
        assert!(copies.offer(FileList { files: vec![out] }).is_err());

        let (offer, _) = offered(&copies, &[("out/a", "one")]);
        let folder = copies.folder("key", "app");
        fs::create_dir_all(&folder).unwrap();
        symlink(outside.path(), folder.join("out")).unwrap();
        offer.copy_to("key", "app").unwrap();
        assert_eq!(text(&folder.join("out/a")), "one");
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_file_that_is_not_what_its_hash_says_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let copies = Arc::new(TestCopies::new(dir.path().to_path_buf()));
        let (offer, _) = copies.offer(FileList { files: vec![file("a", "one")] }).unwrap();
        assert!(offer.keep(&piece("other")).is_err(), "it is not in the list");
        assert!(offer.keep(&Piece { bytes: b"two".to_vec(), ..piece("one") }).is_err());
        let parts = [(0, "o", false), (1, "ne", true)];
        for (offset, bytes, last) in parts {
            offer.keep(&Piece { offset, bytes: bytes.into(), last, ..piece("one") }).unwrap();
        }
        offer.copy_to("key", "app").unwrap();
    }
}
