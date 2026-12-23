//! Closing a project of this machine with what is unsaved in its workspaces: the
//! original's and every one its threads work in, each once. Someone first reviews what
//! is unsaved; the project then closes only as that review says: when nothing is
//! unsaved any more, or throwing away exactly what was reviewed, never a change made
//! after it, nor anything of the project opened again since. A remote project is
//! reviewed and closed alike by its machine, which keeps the review
//! ([`ProjectReview`]).

use std::path::PathBuf;

use super::{Ide, ProjectRef, WorkspaceKey};
use crate::events::{DocumentId, Event, Events, WorkspaceId};
use crate::handle::WorkspaceHandle;
use crate::plugin::remote::{RemoteCloseReview, ReviewedClose, UnsavedDocument};
use crate::runtime::Model;
use crate::workspace::Command;

/// A document with unsaved changes, as it was when reviewed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirtyDocument {
    /// The workspace holding it.
    pub workspace: WorkspaceId,
    /// Which of its project's workspaces that is.
    pub place: WorkspaceKey,
    pub document: DocumentId,
    /// The version of its text then.
    pub version: u64,
    pub path: PathBuf,
}

/// What was unsaved in a project when someone was asked about closing it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloseReview {
    pub owner: ProjectRef,
    /// Which opening of the project it reviewed.
    pub owner_generation: u64,
    pub dirty: Vec<DirtyDocument>,
}

/// How a reviewed project closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseDecision {
    /// Only when nothing is unsaved now.
    Clean,
    /// Throwing away what the review listed, when nothing else is unsaved now.
    Discard,
}

/// What a person is shown before closing a project, of any machine.
#[derive(Clone, Debug)]
pub enum ProjectReview {
    /// Of this machine, reviewed here.
    Here(CloseReview),
    /// Of another machine, which reviewed it and keeps the review.
    There { owner: ProjectRef, owner_generation: u64, review: RemoteCloseReview },
    /// Of another machine whose code-code is too old to review it: what its copy here
    /// holds unsaved, which that machine checks again as it closes.
    Copy { owner: ProjectRef, owner_generation: u64, unsaved: Vec<UnsavedDocument> },
}

impl ProjectReview {
    /// The project reviewed.
    pub fn owner(&self) -> &ProjectRef {
        match self {
            ProjectReview::Here(review) => &review.owner,
            ProjectReview::There { owner, .. } | ProjectReview::Copy { owner, .. } => owner,
        }
    }

    /// The documents found unsaved, with where each is.
    pub fn unsaved(&self) -> Vec<UnsavedDocument> {
        match self {
            ProjectReview::Here(review) => review.dirty.iter().map(|document| UnsavedDocument { path: document.path.clone(), place: document.place.label() }).collect(),
            ProjectReview::There { review, .. } => review.unsaved.clone(),
            ProjectReview::Copy { unsaved, .. } => unsaved.clone(),
        }
    }

    /// Which opening of the project was reviewed.
    fn owner_generation(&self) -> u64 {
        match self {
            ProjectReview::Here(review) => review.owner_generation,
            ProjectReview::There { owner_generation, .. } | ProjectReview::Copy { owner_generation, .. } => *owner_generation,
        }
    }
}

impl CloseReview {
    /// The workspaces holding unsaved documents, each once.
    pub fn workspaces(&self) -> Vec<WorkspaceId> {
        let mut workspaces: Vec<WorkspaceId> = Vec::new();
        for document in &self.dirty {
            if !workspaces.contains(&document.workspace) {
                workspaces.push(document.workspace);
            }
        }
        workspaces
    }
}

impl Ide {
    /// What is unsaved now in the project of this machine at `ix`, in all its workspaces.
    pub fn review_close(&self, ix: usize) -> anyhow::Result<CloseReview> {
        let project = self.projects.get(ix).ok_or_else(|| anyhow::anyhow!("No project {ix}"))?;
        anyhow::ensure!(!project.is_remote(), "{} is a project of another machine", project.name);
        let mut dirty = Vec::new();
        for workspace in project.loaded_here() {
            let workspace = workspace.read();
            let id = workspace.id();
            let place = self.owner_of(id).map_or(WorkspaceKey::Original, |(_, key)| key);
            for doc in workspace.buffers().filter(|doc| doc.is_dirty()) {
                dirty.push(DirtyDocument { workspace: id, place: place.clone(), document: doc.id(), version: doc.changes().version(), path: doc.path.clone() });
            }
        }
        Ok(CloseReview { owner: project.reference(), owner_generation: project.generation, dirty })
    }

    /// Ask whoever runs this engine to end it ([`Event::StopRequested`]). One with unsaved
    /// changes in the projects of this machine ends only when `discard` says to throw them
    /// away; the error lists the files they are in.
    pub fn request_stop(&self, discard: bool) -> anyhow::Result<()> {
        let unsaved: Vec<String> = self
            .loaded_here()
            .iter()
            .flat_map(|workspace| workspace.read().buffers().filter(|doc| doc.is_dirty()).map(|doc| doc.path.display().to_string()).collect::<Vec<_>>())
            .collect();
        anyhow::ensure!(discard || unsaved.is_empty(), "{} file(s) have unsaved changes: {}. Save them first, or discard them", unsaved.len(), unsaved.join(", "));
        self.events.emit(Event::StopRequested);
        Ok(())
    }

    /// Validate every reviewed document before the first write or discard.
    fn validate_review(&self, review: &CloseReview) -> anyhow::Result<usize> {
        let ix = self.index_of(&review.owner)?;
        let current = self.review_close(ix)?;
        anyhow::ensure!(current.owner_generation == review.owner_generation, "{} was closed and opened again since it was reviewed", review.owner.path.display());
        anyhow::ensure!(current.dirty == review.dirty, "{} changed since it was reviewed: review its unsaved files again", self.projects[ix].name);
        Ok(ix)
    }

    /// Close the project `review` reviewed as `decision` says, checked against what is
    /// unsaved in it now. Fails, and it stays open, when it was closed meanwhile (even if
    /// opened again), or something is unsaved that the decision does not cover.
    pub fn close_reviewed(&mut self, review: &CloseReview, decision: CloseDecision) -> anyhow::Result<()> {
        if decision == CloseDecision::Discard {
            let ix = self.validate_review(review)?;
            return self.remove_project(ix);
        }
        let ix = self.index_of(&review.owner)?;
        anyhow::ensure!(self.projects[ix].generation == review.owner_generation, "{} was closed and opened again since it was reviewed", review.owner.path.display());
        let now = self.review_close(ix)?;
        let name = &self.projects[ix].name;
        if !now.dirty.is_empty() {
            let files: Vec<String> = now.dirty.iter().map(|document| document.path.display().to_string()).collect();
            anyhow::bail!("{} file(s) of {name} have unsaved changes: {}. Save them first, or discard them", files.len(), files.join(", "));
        }
        self.remove_project(ix)
    }

    /// Save every reviewed workspace's files, then close the project when nothing is
    /// unsaved in it. Fails, saying what could not be saved, and it stays open.
    pub async fn save_and_close(ide: &Model<Ide>, review: &CloseReview) -> anyhow::Result<()> {
        let handles: Vec<WorkspaceHandle> = {
            let ide = ide.read();
            ide.validate_review(review)?;
            let ids = review.workspaces();
            ide.loaded().into_iter().filter(|handle| ids.contains(&handle.id())).collect()
        };
        let saves: Vec<_> = handles.iter().map(|handle| handle.send(Command::SaveAll)).collect();
        let mut failed = Vec::new();
        for saved in saves {
            if let Err(error) = saved.await {
                failed.push(format!("{error:#}"));
            }
        }
        anyhow::ensure!(failed.is_empty(), "Not everything could be saved: {}", failed.join("; "));
        ide.update(|ide| ide.close_reviewed(review, CloseDecision::Clean))
    }

    /// What is unsaved now in the project `owner`, of any machine, to close it by
    /// ([`Self::close_as_reviewed`]).
    pub async fn review_project(ide: &Model<Ide>, owner: ProjectRef) -> anyhow::Result<ProjectReview> {
        let (owner_generation, path, machine, copy) = {
            let ide = ide.read();
            let ix = ide.index_of(&owner)?;
            let project = &ide.projects[ix];
            let Some(remote) = project.remote() else {
                return Ok(ProjectReview::Here(ide.review_close(ix)?));
            };
            let location = remote.location();
            let machine = ide.machine(&location).cloned().ok_or_else(|| anyhow::anyhow!("{location} is no longer added"))?;
            (project.generation, project.path.clone(), machine, remote.clone())
        };
        Ok(match machine.review_close(path).await? {
            Some(review) => ProjectReview::There { owner, owner_generation, review },
            None => {
                let unsaved = copy.state().docs().iter().filter(|doc| doc.is_dirty()).map(|doc| UnsavedDocument { path: doc.path.clone(), place: WorkspaceKey::Original.label() }).collect();
                ProjectReview::Copy { owner, owner_generation, unsaved }
            }
        })
    }

    /// Close the project `review` reviewed as `how` says, then take it off the list.
    /// Saving saves what was reviewed and closes once nothing is unsaved; discarding
    /// throws away what was reviewed, unless something changed since. Fails, and it
    /// stays open, when it was closed meanwhile (even if opened again) or changed.
    pub async fn close_as_reviewed(ide: &Model<Ide>, review: &ProjectReview, how: ReviewedClose) -> anyhow::Result<()> {
        let (machine, path, copy) = {
            let ide = ide.read();
            let ix = ide.index_of(review.owner())?;
            let project = &ide.projects[ix];
            anyhow::ensure!(project.generation == review.owner_generation(), "{} was closed and opened again since it was reviewed", review.owner().path.display());
            let machine = project.remote().and_then(|remote| ide.machine(&remote.location()).cloned());
            (machine, project.path.clone(), project.handle(ide.frontend))
        };
        match (review, how) {
            (ProjectReview::Here(review), ReviewedClose::Save) => return Ide::save_and_close(ide, review).await,
            (ProjectReview::Here(review), ReviewedClose::Discard) => return ide.update(|ide| ide.close_reviewed(review, CloseDecision::Discard)),
            (ProjectReview::There { review, .. }, how) => {
                let machine = machine.ok_or_else(|| anyhow::anyhow!("{}'s machine is no longer added", path.display()))?;
                machine.close_reviewed(review.review, how).await?;
            }
            (ProjectReview::Copy { .. }, how) => {
                let machine = machine.ok_or_else(|| anyhow::anyhow!("{}'s machine is no longer added", path.display()))?;
                if let Some(copy) = copy.filter(|_| how == ReviewedClose::Save) {
                    copy.send(Command::SaveAll).await?;
                }
                machine.close_project(path, how == ReviewedClose::Discard).await?;
            }
        }
        ide.update(|ide| ide.closed_there(review.owner()))
    }
}

/// Save all the files of `workspaces`, and say whether none is left unsaved; when one
/// is, `events` tells the user that nothing was closed.
pub async fn saved_all(workspaces: &[WorkspaceHandle], events: &Events) -> bool {
    let saves: Vec<_> = workspaces.iter().map(|w| w.send(Command::SaveAll)).collect();
    let mut unsent = None;
    for saved in saves {
        if let Err(error) = saved.await {
            unsent.get_or_insert(error);
        }
    }
    let unsaved: usize = workspaces.iter().map(|w| w.read().dirty_count()).sum();
    if unsaved == 0 {
        return true;
    }
    let why = unsent.map(|error| format!(": {error:#}")).unwrap_or_default();
    events.emit(Event::Error { workspace: None, title: "Nothing was closed".to_string(), message: format!("{unsaved} file(s) could not be saved{why}") });
    false
}

#[cfg(test)]
mod tests {
    use super::{CloseDecision, ProjectReview};
    use crate::events::Event;
    use crate::ide::Ide;
    use crate::plugin::remote::ReviewedClose;
    use crate::ide::thread_workspaces::tests::{edit, in_checkout, opened, own_workspace, repository};
    use crate::plugin::Plugins;
    use crate::runtime;
    use crate::testing::Scratch;
    use crate::workspace::WorkspaceState as _;

    #[test]
    fn closing_counts_each_workspace_once_and_discards_only_what_was_reviewed() {
        let scratch = Scratch::new("close");
        let (app, checkout) = repository(&scratch);
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let (ix, path) = opened(&ide, &app);
        let original = ide.update(|ide| ide.loaded_workspace(ix)).unwrap();
        let own = own_workspace(&ide, &in_checkout("t1", &path, &checkout, 1)).unwrap();
        own_workspace(&ide, &in_checkout("t2", &path, &checkout, 1)).unwrap();
        edit(&original, &app.join("lib.rs"));
        edit(&own, &checkout.worktree.join("app").join("lib.rs"));

        let review = ide.read().review_close(ix).unwrap();
        assert_eq!((review.dirty.len(), review.workspaces().len()), (2, 2), "{review:?}");
        let refused = ide.update(|ide| ide.close_reviewed(&review, CloseDecision::Clean)).unwrap_err();
        assert!(format!("{refused:#}").contains("lib.rs"), "{refused:#}");

        edit(&own, &checkout.worktree.join("app").join("lib.rs"));
        assert!(ide.update(|ide| ide.close_reviewed(&review, CloseDecision::Discard)).is_err(), "a change made after the review was thrown away");
        assert_eq!(ide.read().projects().len(), 1);

        let again = ide.read().review_close(ix).unwrap();
        ide.update(|ide| ide.close_reviewed(&again, CloseDecision::Discard)).unwrap();
        assert!(ide.read().projects().is_empty());
        assert_eq!(std::fs::read_to_string(app.join("lib.rs")).unwrap(), "fn main() {}\n", "discarding wrote nothing");
    }

    #[test]
    fn a_stop_is_refused_while_a_file_is_unsaved_unless_it_is_to_be_thrown_away() {
        let scratch = Scratch::new("stop");
        let (app, _) = repository(&scratch);
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let (ix, _) = opened(&ide, &app);
        let events = ide.read().events().subscribe();
        let stops = || std::iter::from_fn(|| events.try_recv().ok()).filter(|event| matches!(event, Event::StopRequested)).count();
        ide.read().request_stop(false).unwrap();
        assert_eq!(stops(), 1);

        let original = ide.update(|ide| ide.loaded_workspace(ix)).unwrap();
        edit(&original, &app.join("lib.rs"));
        let refused = ide.read().request_stop(false).unwrap_err();
        assert!(format!("{refused:#}").contains("lib.rs"), "{refused:#}");
        assert_eq!(stops(), 0);
        ide.read().request_stop(true).unwrap();
        assert_eq!(stops(), 1);
    }

    #[test]
    fn a_review_of_a_project_closed_since_closes_nothing() {
        let scratch = Scratch::new("reopened");
        let (app, _) = repository(&scratch);
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let (ix, _) = opened(&ide, &app);
        let review = ide.read().review_close(ix).unwrap();
        ide.update(|ide| ide.close_reviewed(&review, CloseDecision::Clean)).unwrap();

        let (ix, _) = opened(&ide, &app);
        assert!(ide.update(|ide| ide.close_reviewed(&review, CloseDecision::Discard)).is_err());
        assert_eq!(ide.read().projects().len(), 1);

        let original = ide.update(|ide| ide.loaded_workspace(ix)).unwrap();
        edit(&original, &app.join("lib.rs"));
        let review = ide.read().review_close(ix).unwrap();
        runtime::block_on(Ide::save_and_close(&ide, &review)).unwrap();
        assert!(ide.read().projects().is_empty());
        assert_eq!(original.read().dirty_count(), 0);
        assert!(std::fs::read_to_string(app.join("lib.rs")).unwrap().contains("changed"));
    }

    #[test]
    fn a_project_closes_as_the_person_answered_about_what_was_reviewed() {
        let scratch = Scratch::new("answered");
        let (app, checkout) = repository(&scratch);
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let (ix, path) = opened(&ide, &app);
        let owner = ide.read().projects()[ix].reference();
        let own = own_workspace(&ide, &in_checkout("t1", &path, &checkout, 1)).unwrap();
        edit(&own, &checkout.worktree.join("app").join("lib.rs"));

        let review = runtime::block_on(Ide::review_project(&ide, owner.clone())).unwrap();
        assert!(matches!(review, ProjectReview::Here(_)));
        let unsaved = review.unsaved();
        assert_eq!(unsaved.len(), 1);
        assert!(unsaved[0].place.contains("checkout"), "{unsaved:?}");

        edit(&own, &checkout.worktree.join("app").join("lib.rs"));
        assert!(runtime::block_on(Ide::close_as_reviewed(&ide, &review, ReviewedClose::Discard)).is_err(), "changed since the person answered");
        assert_eq!(ide.read().projects().len(), 1);

        let review = runtime::block_on(Ide::review_project(&ide, owner)).unwrap();
        runtime::block_on(Ide::close_as_reviewed(&ide, &review, ReviewedClose::Save)).unwrap();
        assert!(ide.read().projects().is_empty());
        assert!(std::fs::read_to_string(checkout.worktree.join("app").join("lib.rs")).unwrap().contains("changed"));
    }

    #[test]
    fn save_rejects_an_edit_after_review() {
        let scratch = Scratch::new("save-after");
        let (app, _) = repository(&scratch);
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let (ix, _) = opened(&ide, &app);
        let original = ide.update(|ide| ide.loaded_workspace(ix)).unwrap();
        let file = app.join("lib.rs");
        edit(&original, &file);
        let review = ide.read().review_close(ix).unwrap();
        edit(&original, &file);
        let answer = runtime::block_on(Ide::save_and_close(&ide, &review));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "fn main() {}\n");
        assert_eq!(ide.read().projects().len(), 1);
        assert!(
            answer.is_err(),
            "answer={answer:?}, open={}, disk={:?}",
            ide.read().projects().len(),
            std::fs::read_to_string(file)
        );
    }
}
