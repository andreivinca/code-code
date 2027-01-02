//! The files of a checkout on their way to a test machine: the list of them, which says what
//! each holds by its hash, so that only what the machine lacks travels ([`SentFolders`]), and
//! the copies it makes of them there ([`TestCopies`]). Neither needs the project to be in Git.

mod copies;
mod listing;

use std::io::{self, Read};
use std::path::{Component, Path};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

pub use copies::{Offer, TestCopies, copy_key};
pub use listing::{Listed, SentFolders};

use crate::hex::hex;

/// How much of a file is read at once.
const READ: usize = 64 * 1024;

/// What a checkout holds, as it was when it was listed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileList {
    pub files: Vec<SentFile>,
}

/// A file of a checkout.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SentFile {
    /// Its path from the top folder sent, with `/` separators.
    pub path: String,
    pub content: Content,
}

/// What a file holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Content {
    File { size: u64, hash: String, executable: bool },
    /// A symbolic link to this path.
    Link { to: String },
}

/// A part of what a file holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    /// The hash of the whole file.
    pub hash: String,
    /// Where in the file it starts: after the piece before it.
    pub offset: u64,
    pub bytes: Vec<u8>,
    /// Whether it is the last of the file.
    pub last: bool,
}

impl FileList {
    /// The hash and the size of what each file holds, links aside.
    pub fn contents(&self) -> impl Iterator<Item = (&str, u64)> {
        self.files.iter().filter_map(|file| match &file.content {
            Content::File { size, hash, .. } => Some((hash.as_str(), *size)),
            Content::Link { .. } => None,
        })
    }

    /// How many bytes its files hold.
    pub fn size(&self) -> u64 {
        self.contents().map(|(_, size)| size).sum()
    }
}

/// The hash of what `bytes` gives until it ends.
fn hash_of(mut bytes: impl Read) -> io::Result<String> {
    let mut hasher = Sha256::new();
    let mut read = vec![0; READ];
    loop {
        match bytes.read(&mut read)? {
            0 => return Ok(hex(&hasher.finalize())),
            length => hasher.update(&read[..length]),
        }
    }
}

/// Whether the link at `path` of a checkout, both as its list writes them, leads to a place
/// inside the checkout.
fn stays_inside(path: &str, to: &str) -> bool {
    let mut depth = path.split('/').count() - 1;
    for component in Path::new(to).components() {
        match component {
            Component::CurDir => {}
            Component::Normal(_) => depth += 1,
            Component::ParentDir if depth > 0 => depth -= 1,
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::stays_inside;

    #[test]
    fn a_link_out_of_the_checkout_is_told_from_one_inside_it() {
        assert!(stays_inside("a/b/link", "../../c"));
        assert!(stays_inside("link", "a/../b"));
        assert!(!stays_inside("a/link", "../../c"));
        assert!(!stays_inside("link", ".."));
        assert!(!stays_inside("link", "/etc/hosts"));
    }
}
