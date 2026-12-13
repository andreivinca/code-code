// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf: crates/loft-core/src/remote.rs, and changed: only `FilesExist` and `ReadPath`, unconfined, with `read_file_at` from crates/loft-core/src/workbench.rs. The chat's host serves no browser sessions: its clients are this computer's, or come through SSH as its user, which Agentloft doesn't confine either.
//! Which paths in an agent's reply are files on the host's computer, and
//! those files for clients on other computers (images in threads).

use crate::{Core, CoreResult, expand_tilde, internal};
use loft_protocol::{ErrorBody, ErrorCode, FileContent, FsRoot, ThreadId};
use std::path::{Path, PathBuf};

/// The most of a file one `ReadFile` answer holds (the frame limit is 16 MiB
/// after base64); the rest is asked for from an offset.
const MAX_READ: u64 = 10 * 1024 * 1024;

fn bad(msg: impl Into<String>) -> ErrorBody {
    ErrorBody::new(ErrorCode::BadRequest, msg)
}

impl Core {
    /// `Request::FilesExist`: which of `paths` are files (see
    /// [`Core::file_at`]).
    pub(crate) fn files_exist(&self, paths: &[String], thread_id: Option<&ThreadId>) -> Vec<bool> {
        paths
            .iter()
            .take(loft_protocol::MAX_FILES_EXIST)
            .map(|p| self.file_at(p, thread_id).is_some())
            .chain(std::iter::repeat(false))
            .take(paths.len())
            .collect()
    }

    /// A file by its path on this machine (`Request::ReadPath`).
    pub(crate) fn read_path(
        &self,
        path: &str,
        thread_id: Option<&ThreadId>,
        offset: u64,
    ) -> CoreResult<FileContent> {
        let full = self
            .file_at(path, thread_id)
            .ok_or_else(|| ErrorBody::new(ErrorCode::NotFound, "no such file"))?;
        self.read_file_at(&full, path, offset)
    }

    /// Where the file `path` names is, if it is one: `~`, `file://` and
    /// paths relative to the thread's folder allowed.
    fn file_at(&self, path: &str, thread_id: Option<&ThreadId>) -> Option<PathBuf> {
        let given = path.strip_prefix("file://").unwrap_or(path);
        let mut full = expand_tilde(given);
        if !full.is_absolute() {
            let thread = thread_id?;
            full = self
                .root_dir(&FsRoot::Thread(thread.clone()))
                .ok()?
                .join(full);
        }
        std::fs::metadata(&full)
            .is_ok_and(|m| m.is_file())
            .then_some(full)
    }

    /// Read `path` (already checked by the caller) from `offset` on, as much
    /// as one answer holds, reported under `name`.
    pub(crate) fn read_file_at(
        &self,
        path: &Path,
        name: &str,
        offset: u64,
    ) -> CoreResult<FileContent> {
        use std::io::{Read as _, Seek as _, SeekFrom};
        let meta = std::fs::metadata(path).map_err(|e| bad(format!("{name}: {e}")))?;
        if meta.is_dir() {
            return Err(bad(format!("{name} is a directory")));
        }
        let mut file = std::fs::File::open(path).map_err(|e| bad(format!("{name}: {e}")))?;
        let offset = offset.min(meta.len());
        if offset > 0 {
            file.seek(SeekFrom::Start(offset)).map_err(internal)?;
        }
        let left = meta.len() - offset;
        let mut bytes = Vec::with_capacity(left.min(MAX_READ) as usize);
        file.take(MAX_READ)
            .read_to_end(&mut bytes)
            .map_err(internal)?;
        let sniff = &bytes[..bytes.len().min(8192)];
        Ok(FileContent {
            rel_path: name.to_owned(),
            abs_path: path.to_string_lossy().into_owned(),
            size: meta.len(),
            binary: sniff.contains(&0),
            truncated: offset + (bytes.len() as u64) < meta.len(),
            offset,
            bytes: bytes.into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::{Core, CoreOptions};
    use loft_protocol::{Request, Response};

    #[tokio::test]
    async fn read_path_answers_a_file_by_its_absolute_path() {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("sent.png");
        let bytes = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        std::fs::write(&image, bytes).unwrap();
        let store = loft_store::Store::open_in_memory().unwrap();
        let core = Core::new(store, Vec::new(), CoreOptions::default());
        let request = Request::ReadPath {
            path: image.to_string_lossy().into_owned(),
            thread_id: None,
            offset: 0,
        };
        let Ok(Response::File { file }) = core.handle(request).await else {
            panic!("no file");
        };
        assert_eq!(file.bytes.0.as_ref(), bytes);
        assert!(!file.truncated);
    }
}
