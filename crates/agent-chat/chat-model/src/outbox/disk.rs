//! The outbox on disk, in a folder only the user reads: each message in a file of its own,
//! beside one with what is attached to it.
//!
//! Every program that runs has a box of its own in the folder, which it locks as long as it
//! runs. One that starts takes over the boxes nobody has, with what was left in them, and one
//! that runs those left with messages since, so a message is only ever in the hands of one program.

use std::collections::HashMap;
use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use code_code_storage::save_json;
use loft_protocol::{Attachment, MessageId};

use super::{State, Unsent};

/// The file in a box its program locks.
const LOCK: &str = "lock";
const MESSAGE: &str = "json";
const FILES: &str = "files";

/// What the boxes taken over hold.
pub(super) struct Found {
    /// In the order written.
    pub messages: Vec<Unsent>,
    /// The files of those that could not be read, which stay as they are.
    pub unreadable: Vec<PathBuf>,
}

pub(super) struct Disk {
    /// The folder of the boxes.
    dir: PathBuf,
    /// Where the messages written from now on go.
    own: PathBuf,
    /// The box of each message kept.
    boxes: HashMap<MessageId, PathBuf>,
    /// Those of the boxes this program has.
    locks: Vec<File>,
}

/// A program this one is starting may share the locks until it runs: closing the files would
/// leave the boxes locked until then.
impl Drop for Disk {
    fn drop(&mut self) {
        for lock in &self.locks {
            let _ = lock.unlock();
        }
    }
}

impl Disk {
    /// The one in the folder `dir`, with what the boxes nobody else has hold.
    pub(super) fn open(dir: &Path) -> io::Result<(Self, Found)> {
        create_private(dir)?;
        let mut free = Vec::new();
        for path in boxes_in(dir)? {
            free.extend(lock(&path)?.map(|lock| (path, lock)));
        }
        if free.is_empty() {
            free.push(new_box(dir)?);
        }
        let mut disk = Self { dir: dir.to_path_buf(), own: free[0].0.clone(), boxes: HashMap::new(), locks: Vec::new() };
        let found = disk.take(free)?;
        Ok((disk, found))
    }

    /// Take over the boxes that hold messages and nobody has any more.
    pub(super) fn take_left(&mut self) -> io::Result<Found> {
        let mut left = Vec::new();
        for path in boxes_in(&self.dir)? {
            if !messages_in(&path)?.is_empty() {
                left.extend(lock(&path)?.map(|lock| (path, lock)));
            }
        }
        self.take(left)
    }

    /// Have the boxes `free`, locked, be this program's; what they hold.
    fn take(&mut self, free: Vec<(PathBuf, File)>) -> io::Result<Found> {
        let (mut messages, mut unreadable) = (Vec::new(), Vec::new());
        for (path, lock) in free {
            for found in messages_in(&path)? {
                match read_message(&found) {
                    Some(message) => {
                        self.boxes.insert(message.id.clone(), path.clone());
                        messages.push(message);
                    }
                    None => unreadable.push(found),
                }
            }
            self.locks.push(lock);
        }
        messages.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(Found { messages, unreadable })
    }

    /// Keep `message` as it is now. What is attached to it never changes.
    pub(super) fn save(&mut self, message: &Unsent) -> io::Result<()> {
        let path = match self.boxes.get(&message.id) {
            Some(path) => path,
            None => {
                if !message.files.is_empty() {
                    save_json(&file(&self.own, &message.id, FILES), &*message.files)?;
                }
                self.boxes.entry(message.id.clone()).or_insert(self.own.clone())
            }
        };
        save_json(&file(path, &message.id, MESSAGE), message)
    }

    /// Let go of the message `id`.
    pub(super) fn erase(&mut self, id: &MessageId) -> io::Result<()> {
        let Some(path) = self.boxes.remove(id) else {
            return Ok(());
        };
        remove(&file(&path, id, MESSAGE))?;
        remove(&file(&path, id, FILES))
    }
}

fn file(path: &Path, id: &MessageId, kind: &str) -> PathBuf {
    path.join(format!("{id}.{kind}"))
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Create the folder `path` for this user only, unless it exists.
fn create_private(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder.create(path)
}

/// The lock of the box at `path`; `None` while another program has it.
fn lock(path: &Path) -> io::Result<Option<File>> {
    let lock = File::options().create(true).write(true).truncate(false).open(path.join(LOCK))?;
    match lock.try_lock() {
        Ok(()) => Ok(Some(lock)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

/// A box in `dir` beside those other programs have.
fn new_box(dir: &Path) -> io::Result<(PathBuf, File)> {
    let mut number = 1;
    loop {
        let path = dir.join(number.to_string());
        create_private(&path)?;
        if let Some(lock) = lock(&path)? {
            return Ok((path, lock));
        }
        number += 1;
    }
}

fn boxes_in(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut boxes: Vec<PathBuf> = fs::read_dir(dir)?.filter_map(|entry| Some(entry.ok()?.path())).filter(|path| path.is_dir()).collect();
    boxes.sort();
    Ok(boxes)
}

/// The files of the messages in the box at `path`.
fn messages_in(path: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(path)? {
        let path = entry?.path();
        if path.extension().is_some_and(|kind| kind == MESSAGE) {
            found.push(path);
        }
    }
    Ok(found)
}

fn read_message(path: &Path) -> Option<Unsent> {
    let mut message: Unsent = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    let files: Vec<Attachment> = match fs::read(path.with_extension(FILES)) {
        Ok(bytes) => serde_json::from_slice(&bytes).ok()?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(_) => return None,
    };
    message.files = Rc::new(files);
    if message.state == State::Held {
        message.state = State::Refused { reason: "the program ended while the thread's workspace was being changed".into(), tried: false };
    }
    Some(message)
}
