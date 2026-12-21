//! An image viewed through the workspace's document tab, as on the desktop.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, ensure};
use code_code_core::events::{DocumentId, WorkspaceId};
use code_code_core::workspace::{Command, Content, Document, Reply, TabList, Unsaved};
use code_code_core::{document, paths};
use code_code_remote_protocol::{self as protocol, Request, Response, WorkspaceUpdate};
use tokio::sync::{Mutex, watch};

use super::{QUICK_ANSWER, Session, lock, unexpected};

/// Attach sends a full snapshot after the answer. Keep only the tabs, only
/// until the caller has identified the image, even if both arrive together.
#[derive(Default)]
pub(super) struct Documents(HashMap<WorkspaceId, watch::Sender<Option<TabList<Document>>>>);

impl Documents {
    pub(super) fn attached(&mut self, workspace: WorkspaceId) {
        self.0.insert(workspace, watch::Sender::new(None));
    }

    pub(super) fn update(&self, workspace: WorkspaceId, update: WorkspaceUpdate) {
        let Some(tabs) = self.0.get(&workspace) else { return };
        match update.into_documents() {
            Some(docs) => tabs.send_replace(Some(docs)),
            None if tabs.borrow().is_none() => tabs.send_replace(Some(TabList::default())),
            None => return,
        };
    }

    pub(super) fn closed(&mut self, workspace: WorkspaceId) {
        self.0.remove(&workspace);
    }

    pub(super) fn clear(&mut self) {
        self.0.clear();
    }
}

/// Serialize the check and open with the last viewer closing. Only tabs
/// created by this session have a count.
pub(super) type OpenImages = Mutex<HashMap<(WorkspaceId, DocumentId), usize>>;

/// A viewer's claim on a document. Dropping it releases its attachment.
pub struct ImageTab {
    session: Session,
    workspace: WorkspaceId,
    id: DocumentId,
    runtime: tokio::runtime::Handle,
}

impl Session {
    /// Open a raster file on the same workspace and revision as its explorer.
    pub async fn open_image(&self, project: PathBuf, thread: Option<(String, u64)>, path: PathBuf) -> Result<ImageTab> {
        ensure!(document::is_image(&path), "Expected an image file");
        let request = match thread {
            Some((thread_id, revision)) => {
                ensure!(protocol::validates_threads(self.welcome().protocol), "Update code-code on the computer to open a thread's files");
                Request::AttachThread { project_path: project, thread_id, expected_revision: Some(revision) }
            }
            None => Request::Attach { path: project },
        };
        // Finish a sent open even when the viewer disappears in flight.
        // Its unclaimed ImageTab will then close the document and detach.
        let session = self.clone();
        tokio::spawn(async move {
            let mut opened = session.inner.images.lock().await;
            let workspace = match session.request(request).await? {
                Response::Attached { workspace, .. } => workspace,
                other => return Err(unexpected(&other)),
            };
            let found = session.image_document(workspace, &path).await;
            lock(&session.inner.shared.routes).documents.closed(workspace);
            let (id, created) = match found {
                Ok(found) => found,
                Err(error) => {
                    let _ = session.request(Request::Detach { workspace }).await;
                    return Err(error);
                }
            };
            if created {
                opened.insert((workspace, id), 1);
            } else if let Some(count) = opened.get_mut(&(workspace, id)) {
                *count += 1;
            }
            drop(opened);
            Ok(ImageTab { session, workspace, id, runtime: tokio::runtime::Handle::current() })
        }).await?
    }

    /// Reuse an existing tab without activating it. A newly opened tab is
    /// identified by its path, never by the selection of another frontend.
    async fn image_document(&self, workspace: WorkspaceId, path: &Path) -> Result<(DocumentId, bool)> {
        let mut tabs = lock(&self.inner.shared.routes).documents.0.get(&workspace).context("The project was closed")?.subscribe();
        let find = |docs: &TabList<Document>| {
            docs.iter().find(|doc| matches!(doc.content(), Content::Image) && paths::same_remote_folder(&path.to_string_lossy(), &doc.path)).map(Document::id)
        };
        let existing = {
            let initial = tokio::time::timeout(QUICK_ANSWER, tabs.wait_for(Option::is_some)).await.context("The project did not send its tabs")??;
            initial.as_ref().and_then(find)
        };
        if let Some(id) = existing {
            return Ok((id, false));
        }
        let command = Command::OpenFile { path: path.to_owned(), focus: false };
        self.command(workspace, command).await?;
        let opened = tokio::time::timeout(QUICK_ANSWER, tabs.wait_for(|docs| docs.as_ref().and_then(find).is_some())).await.context("The image did not open")??;
        Ok((opened.as_ref().and_then(find).context("The image was closed")?, true))
    }

    async fn command(&self, workspace: WorkspaceId, command: Command) -> Result<Reply> {
        match self.request(Request::Command { workspace, command }).await? {
            Response::Reply(reply) => Ok(reply),
            other => Err(unexpected(&other)),
        }
    }
}

impl ImageTab {
    /// The original file of the document, including all frames of an icon.
    pub async fn bytes(&self) -> Result<Vec<u8>> {
        protocol::files::image_bytes(self.id, |command| self.session.command(self.workspace, command)).await
    }
}

impl Drop for ImageTab {
    fn drop(&mut self) {
        let (session, workspace, id) = (self.session.clone(), self.workspace, self.id);
        self.runtime.spawn(async move {
            let mut opened = session.inner.images.lock().await;
            if let Some(count) = opened.get_mut(&(workspace, id)) {
                *count -= 1;
                if *count == 0 {
                    opened.remove(&(workspace, id));
                    let _ = session.command(workspace, Command::CloseDocument { id, unsaved: Unsaved::Keep }).await;
                }
            }
            let _ = session.request(Request::Detach { workspace }).await;
        });
    }
}
