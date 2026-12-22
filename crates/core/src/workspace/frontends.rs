//! A document has one buffer, disk version and language-server lifetime. Only
//! editor state is private to the frontend. A command borrows the buffers for
//! its own editors synchronously; no borrow crosses a Pending or an await.

use std::collections::{BTreeMap, HashMap};
use std::ops::{Index, IndexMut};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

use lsp_types::{Position, Range};

use super::documents::Presentation;
use super::navigation::NavigationHistory;
use super::{Document, Focus, TabList, Workspace};
use crate::events::{DocumentId, FrontendId};

/// A read-only viewer takes a location, in one-based characters, without
/// subscribing to buffers, terminals or other workspace updates.
pub type Navigate = dyn Fn(&Path, usize, usize);

#[derive(Default)]
pub(super) struct Editors {
    pub(super) tabs: TabList<Presentation>,
    pub(super) navigation: NavigationHistory,
    focus: (Focus, u64),
}

#[derive(Default)]
pub(super) struct Documents {
    pub tabs: TabList<Document>,
    // Buffers used by other frontends only. Never persisted as local tabs.
    other: Vec<Document>,
}

impl Documents {
    pub fn len(&self) -> usize {
        self.tabs.len() + self.other.len()
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Document> {
        self.tabs.iter().chain(&self.other)
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Document> {
        self.tabs.iter_mut().chain(&mut self.other)
    }

    pub fn position(&self, predicate: impl FnMut(&Document) -> bool) -> Option<usize> {
        self.iter().position(predicate)
    }

    pub fn remove(&mut self, ix: usize) -> Option<Document> {
        if ix < self.tabs.len() {
            self.tabs.remove(ix)
        } else if ix < self.len() {
            Some(self.other.swap_remove(ix - self.tabs.len()))
        } else {
            None
        }
    }

    pub fn show(&mut self, ix: usize) -> usize {
        if ix < self.tabs.len() {
            return ix;
        }
        let mut doc = self.other.swap_remove(ix - self.tabs.len());
        doc.reset_presentation();
        self.tabs.push(doc)
    }

    /// Move buffers between the visible set and the background without copying text.
    fn exchange(&mut self, next: TabList<Presentation>) -> TabList<Presentation> {
        let old = self.tabs.map(Document::presentation);
        // Keep background buffers in stable order for close reviews.
        let mut pool: BTreeMap<_, _> = std::mem::take(&mut self.tabs).into_items()
            .chain(self.other.drain(..)).map(|doc| (doc.id(), doc)).collect();
        self.tabs = next.map(|state| {
            let mut doc = pool.remove(&state.id).expect("subscribed buffer");
            doc.present(state);
            doc
        });
        self.other.extend(pool.into_values());
        old
    }
}

impl Index<usize> for Documents {
    type Output = Document;

    fn index(&self, ix: usize) -> &Document {
        self.tabs.get(ix).unwrap_or_else(|| &self.other[ix - self.tabs.len()])
    }
}

impl IndexMut<usize> for Documents {
    fn index_mut(&mut self, ix: usize) -> &mut Document {
        let n = self.tabs.len();
        if ix < n {
            &mut self.tabs[ix]
        } else {
            &mut self.other[ix - n]
        }
    }
}

/// The frontends besides the host's own window: those of other machines and phones, each
/// with editors of its own on the workspace's buffers.
#[derive(Default)]
pub(super) struct Frontends {
    /// The editors of each that is connected.
    clients: HashMap<FrontendId, Editors>,
    /// The one whose command runs now, and the host's own editors meanwhile
    /// ([`Workspace::with_editors`]).
    parked_host: Option<(FrontendId, Editors)>,
    /// Those an editor of which took focus, the last one last.
    recent: Vec<FrontendId>,
    /// Those that only show the place a jump leads to.
    viewers: HashMap<FrontendId, Weak<Navigate>>,
    /// The one that started the debugger, whose editor follows it; `None` for the host's.
    debug_owner: Option<FrontendId>,
}

impl Frontends {
    /// `id`, when it is one connected with editors of its own.
    pub(super) fn client(&self, id: FrontendId) -> Option<FrontendId> {
        self.clients.contains_key(&id).then_some(id)
    }

    /// Put the caret of `client` in document `id`; whether it is one connected.
    pub(super) fn place_caret(&mut self, client: FrontendId, id: DocumentId, position: Position, selection: Option<Range>) -> bool {
        let Some(editors) = self.clients.get_mut(&client) else {
            return false;
        };
        if let Some(tab) = editors.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.cursor = position;
            tab.selection = selection;
        }
        true
    }

    /// The one served now.
    pub(super) fn serving(&self) -> Option<FrontendId> {
        self.parked_host.as_ref().map(|(id, _)| *id)
    }

    /// The one whose editor follows the debugger, or that is served now.
    pub(super) fn debugging(&self) -> Option<FrontendId> {
        self.serving().or(self.debug_owner)
    }

    /// The editors not borrowed now: those of every client, and the host's while a client
    /// is served.
    pub(super) fn others_mut(&mut self) -> impl Iterator<Item = &mut Editors> {
        self.clients.values_mut().chain(self.parked_host.iter_mut().map(|(_, host)| host))
    }

    /// Whether another editor than those borrowed now has document `id` open.
    fn share(&self, id: DocumentId) -> bool {
        self.clients.values().chain(self.parked_host.iter().map(|(_, host)| host)).any(|editors| editors.tabs.iter().any(|tab| tab.id == id))
    }

    /// Take document `id` out of every editor not borrowed now.
    fn forget(&mut self, id: DocumentId) {
        for editors in self.others_mut() {
            if let Some(ix) = editors.tabs.position(|tab| tab.id == id) {
                editors.tabs.remove(ix);
            }
        }
    }

    fn is_connected(&self, id: FrontendId) -> bool {
        self.clients.contains_key(&id) || self.viewers.get(&id).is_some_and(|viewer| viewer.strong_count() > 0)
    }
}

impl Workspace {
    pub fn buffers(&self) -> impl Iterator<Item = &Document> {
        self.docs.iter()
    }

    /// Read a snapshot without installing the client's presentation on the
    /// host. Only subscribed documents need to be copied for a wire update.
    pub fn editor_snapshot(&self, client: Option<FrontendId>) -> (TabList<Document>, (Focus, u64)) {
        let Some(id) = client else {
            return (self.docs.tabs.clone(), self.focus);
        };
        let editors = &self.frontends.clients[&id];
        let buffers: HashMap<_, _> = self.buffers().map(|doc| (doc.id(), doc)).collect();
        let docs = editors.tabs.map(|tab| {
            let mut doc = buffers[&tab.id].clone();
            doc.present(tab);
            doc
        });
        (docs, editors.focus)
    }

    /// An edit must still refer to a buffer open on this connection.
    pub fn editor_buffer(&self, client: Option<FrontendId>, id: DocumentId) -> Option<&Document> {
        match client {
            None => self.docs.tabs.iter().find(|doc| doc.id() == id),
            Some(client) => {
                self.frontends.clients.get(&client)?.tabs.iter().find(|tab| tab.id == id)?;
                self.buffers().find(|doc| doc.id() == id)
            }
        }
    }

    pub fn attach_editors(&mut self, client: FrontendId) {
        self.frontends.clients.entry(client).or_default();
        self.remember_editor(Some(client));
    }

    pub fn detach_editors(&mut self, client: FrontendId) {
        self.frontends.clients.remove(&client);
        self.frontends.recent.retain(|id| *id != client);
        if self.frontends.debug_owner == Some(client) {
            self.frontends.debug_owner = None;
        }
        // Never lose an unsaved buffer on a broken connection. It remains
        // available on reopen and is included in project close review.
        for ix in (self.docs.tabs.len()..self.docs.len()).rev() {
            let doc = &self.docs[ix];
            if !doc.is_dirty() && !self.frontends.share(doc.id()) {
                self.drop_buffer(ix);
            }
        }
        self.changed();
    }

    /// Closing a tab only releases this frontend's interest in the buffer.
    pub(super) fn release_tab(&mut self, ix: usize) {
        if self.frontends.share(self.docs[ix].id()) {
            self.docs.other.push(self.docs.tabs.remove(ix).unwrap());
        } else {
            self.drop_buffer(ix);
        }
    }

    /// Deletion and settled diffs invalidate the buffer in every view.
    pub(super) fn drop_buffer(&mut self, ix: usize) {
        let Some(doc) = self.docs.remove(ix) else {
            return;
        };
        self.frontends.forget(doc.id());
        if !doc.is_diff() {
            self.server_doc_closed(&doc.path);
        }
    }

    /// Select the requesting frontend for synchronous editor operations. The
    /// host's own tabs and history are restored before any event is dispatched.
    pub fn with_editors<R>(&mut self, client: Option<FrontendId>, f: impl FnOnce(&mut Self) -> R) -> R {
        let Some(id) = client.filter(|_| self.frontends.parked_host.is_none()) else {
            return f(self);
        };
        let Some(editors) = self.frontends.clients.remove(&id) else {
            return f(self);
        };
        self.frontends.parked_host = Some((id, self.exchange_editors(editors)));
        let result = f(self);
        let (_, local) = self.frontends.parked_host.take().unwrap();
        let editors = self.exchange_editors(local);
        self.frontends.clients.insert(id, editors);
        result
    }

    fn exchange_editors(&mut self, next: Editors) -> Editors {
        Editors {
            tabs: self.docs.exchange(next.tabs),
            navigation: std::mem::replace(&mut self.navigation, next.navigation),
            focus: std::mem::replace(&mut self.focus, next.focus),
        }
    }

    /// A remote rename or deletion may also change the host's saved paths.
    pub(super) fn local_files(&self) -> (Vec<PathBuf>, Option<PathBuf>) {
        if let Some((_, local)) = &self.frontends.parked_host {
            let path = |tab: &Presentation| {
                self.docs.iter().find(|doc| doc.id() == tab.id && doc.is_on_disk()).map(|doc| doc.path.clone())
            };
            (local.tabs.iter().filter_map(path).collect(), local.tabs.active().and_then(path))
        } else {
            let path = |doc: &Document| doc.is_on_disk().then(|| doc.path.clone());
            (self.docs.tabs.iter().filter_map(path).collect(), self.docs.tabs.active().and_then(path))
        }
    }

    /// Keep a fallback when a phone goes into the background or a desktop
    /// disconnects. The host editor is the default when it took focus last.
    pub(super) fn remember_editor(&mut self, client: Option<FrontendId>) {
        let Some(id) = client else {
            self.frontends.recent.clear();
            return;
        };
        if self.frontends.recent.last() != Some(&id) {
            self.frontends.recent.retain(|other| *other != id && (self.frontends.clients.contains_key(other) || self.frontends.viewers.contains_key(other)));
            self.frontends.recent.push(id);
        }
    }

    pub fn editor_target(&self, requested: Option<FrontendId>) -> Option<FrontendId> {
        requested.into_iter().chain(self.frontends.recent.iter().rev().copied()).find(|id| self.frontends.is_connected(*id))
    }

    pub fn follow_navigation(&mut self, client: FrontendId, viewer: &Rc<Navigate>) {
        self.frontends.viewers.retain(|_, viewer| viewer.strong_count() > 0);
        self.frontends.viewers.insert(client, Rc::downgrade(viewer));
        self.remember_editor(Some(client));
    }

    pub fn open_at_for(&mut self, client: Option<FrontendId>, path: &Path, line: usize, column: usize) {
        if let Some(viewer) = client.and_then(|id| self.frontends.viewers.get(&id)?.upgrade()) {
            viewer(path, line, column);
        } else {
            self.with_editors(client, |w| w.open_at(path, line, column));
        }
    }

    pub fn remember_debug_owner(&mut self, owner: Option<FrontendId>) {
        self.frontends.debug_owner = owner;
    }
}

#[cfg(test)]
mod tests {
    use crate::events::FrontendId;
    use crate::workspace::{Command, FileView, Focus, Unsaved, WorkspaceState as _, test_support};
    use lsp_types::Position;

    #[test]
    fn leaving_the_phone_viewer_returns_unbound_jumps_to_the_previous_editor() {
        let desktop = FrontendId::next();
        let phone = FrontendId::next();
        test_support::workspace().update(|w| {
            w.attach_editors(desktop);
            let viewer: std::rc::Rc<super::Navigate> = std::rc::Rc::new(|_, _, _| {});
            w.follow_navigation(phone, &viewer);
            assert_eq!(w.editor_target(None), Some(phone));
            assert_eq!(w.editor_target(Some(desktop)), Some(desktop));
            drop(viewer);
            assert_eq!(w.editor_target(None), Some(desktop));
            w.detach_editors(desktop);
            assert_eq!(w.editor_target(None), None);
        });
    }

    #[test]
    fn a_stop_navigates_only_the_debug_owner_even_after_another_editor_takes_focus() {
        let dir = test_support::scratch_dir("debug-owner");
        let path = dir.join("test.md");
        std::fs::write(&path, "first\nsecond\nthird").unwrap();
        let owner = FrontendId::next();
        let other = FrontendId::next();
        test_support::workspace().update(|w| {
            w.attach_editors(owner);
            w.remember_debug_owner(Some(owner));
            w.attach_editors(other);
            w.open_file(&path, false);
            let id = w.docs()[0].id();
            let frame = serde_json::from_value(serde_json::json!({
                "id": 1, "name": "main", "source": {"path": path}, "line": 2, "column": 4
            })).unwrap();
            w.show_frame(&frame);
            assert_eq!(w.docs()[0].file_view(), Some(FileView::Preview));
            assert_eq!(w.docs()[0].cursor(), Position::default());
            assert_eq!(w.editor_target(None), Some(other));
            w.with_editors(Some(other), |w| assert!(w.docs().is_empty()));
            w.with_editors(Some(owner), |w| {
                let doc = w.docs().active().unwrap();
                assert_eq!(doc.id(), id);
                assert_eq!(doc.cursor(), Position::new(1, 3));
                assert_eq!(doc.file_view(), Some(FileView::Source));
                assert_eq!(w.focus_request().0, Focus::Document(id));
            });
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn shared_text_survives_discard_in_one_view_and_disconnect_in_the_other() {
        let dir = test_support::scratch_dir("shared-text");
        let path = dir.join("a.rs");
        std::fs::write(&path, "saved").unwrap();
        let remote = FrontendId::next();
        let local = FrontendId::next();
        test_support::workspace().update(|w| {
            w.attach_editors(remote);
            drop(w.apply(remote, Command::OpenFile { path: path.clone(), focus: false }));
            assert!(w.docs().is_empty());
            w.open_file(&path, false);
            let id = w.docs()[0].id();
            w.set_document_text(id, "typed".into(), remote);
            let version = w.docs()[0].changes().version();
            w.close_document(id, Unsaved::Discard { version }, local).unwrap();
            assert!(w.docs().is_empty());
            w.with_editors(Some(remote), |w| assert_eq!(w.docs()[0].text(), Some("typed")));
            w.detach_editors(remote);
            assert_eq!(w.dirty_count(), 1);
            w.open_file(&path, false);
            assert_eq!(w.docs()[0].text(), Some("typed"));
            w.save_document(id, false).unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "typed");
        });
        std::fs::remove_dir_all(dir).unwrap();
    }
}
