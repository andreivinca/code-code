//! This machine's projects, machines and who connects to it as a client asks for them: their lists, and
//! opening, closing, making and changing a project.

use std::path::{Path, PathBuf};

use code_code_core::Ide;
use code_code_core::ide::{CloseDecision, ProjectEntry};
use code_code_core::machine_name::reached_through;
use code_code_core::plugin::remote::{CallerChange, Callers, RemoteCloseReview, RemoteProjectInfo, ReviewedClose, UnsavedDocument};
use code_code_core::plugin::view::FormValues;
use code_code_core::runtime::{LocalFuture, Model};
use code_code_core::workspace::{Reply, create_folder};
use code_code_remote_protocol::{Response, ServerMessage};

use super::super::listing::list_directory;
use super::Session;

impl Session {
    /// The projects of this machine's list.
    pub(super) fn projects(&self) -> anyhow::Result<Vec<RemoteProjectInfo>> {
        let ide = self.ide()?;
        let projects = ide.read().projects().iter().filter(|p| !p.is_remote()).map(ProjectEntry::info).collect();
        Ok(projects)
    }

    /// The names of the machines added here.
    pub(super) fn machines(&self) -> anyhow::Result<Vec<String>> {
        let ide = self.ide()?;
        let machines = ide.read().machines().iter().map(|entry| entry.name()).filter(|name| reached_through(name).is_none()).collect();
        Ok(machines)
    }

    /// Who connects to this machine.
    pub(super) fn callers(&self) -> anyhow::Result<Callers> {
        self.ide()?.read().callers().ok_or_else(|| anyhow::anyhow!("This machine's code-code is not reached yet"))
    }

    /// Do what `change` says about one that connects to this machine.
    pub(super) fn change_callers(&self, change: CallerChange) -> LocalFuture<anyhow::Result<Response>> {
        let changing = self.ide().map(|ide| ide.update(|ide| ide.change_callers(change)));
        Box::pin(async move { changing?.await.map(|()| Response::Reply(Reply::Done)) })
    }

    /// Send who connects to this machine, when the client watches it and it changed.
    pub(super) fn send_callers(&mut self) {
        let Ok(callers) = self.callers() else {
            return;
        };
        if let Some(callers) = self.watched_callers.changed(callers) {
            self.send(ServerMessage::Callers(callers));
        }
    }

    /// Whether this machine is a test machine.
    pub(super) fn is_test_machine(&self) -> anyhow::Result<bool> {
        self.ide()?.read().is_test_machine(None).ok_or_else(|| anyhow::anyhow!("This machine's code-code is not reached yet"))
    }

    /// Make this machine a test machine, or no longer one.
    pub(super) fn set_test_machine(&self, on: bool) -> LocalFuture<anyhow::Result<Response>> {
        let changing = self.ide().map(|ide| ide.update(|ide| ide.set_test_machine(None, on)));
        Box::pin(async move { changing?.await.map(|()| Response::Reply(Reply::Done)) })
    }

    /// Send whether this machine is a test machine, when the client watches it and it changed.
    pub(super) fn send_test_machine(&mut self) {
        let Ok(is_one) = self.is_test_machine() else {
            return;
        };
        if let Some(is_one) = self.watched_test_machine.changed(is_one) {
            self.send(ServerMessage::TestMachine(is_one));
        }
    }

    /// Send the list of projects, when the client watches it and it changed.
    pub(super) fn send_projects(&mut self) {
        let Ok(projects) = self.projects() else {
            return;
        };
        if let Some(projects) = self.watched_projects.changed(projects) {
            self.send(ServerMessage::Projects(projects));
        }
    }

    /// Send the machines added here, when the client watches them and they changed.
    pub(super) fn send_machines(&mut self) {
        let Ok(machines) = self.machines() else {
            return;
        };
        if let Some(machines) = self.watched_machines.changed(machines) {
            self.send(ServerMessage::Machines(machines));
        }
    }

    /// Close the project at `path`, unless anything is unsaved in its workspaces: the
    /// client throws unsaved changes away only once it reviewed them ([`Self::review_close`]).
    pub(super) fn close_project(&self, path: &Path, discard: bool) -> anyhow::Result<Response> {
        let ide = self.ide()?;
        let ix = self.project_index(&ide, path)?;
        ide.update(|ide| ide.close_local_project(ix, false)).map_err(|error| match discard {
            true => anyhow::anyhow!("{error:#}. They are thrown away only once reviewed: update code-code on the machine closing it"),
            false => error,
        })?;
        Ok(Response::Reply(Reply::Done))
    }

    /// What the project at `path` has unsaved in all its workspaces, kept to close it by.
    pub(super) fn review_close(&mut self, path: &Path) -> anyhow::Result<Response> {
        let ide = self.ide()?;
        let ix = self.project_index(&ide, path)?;
        let review = ide.read().review_close(ix)?;
        let unsaved = review.dirty.iter().map(|document| UnsavedDocument { path: document.path.clone(), place: document.place.label() }).collect();
        // A dialog can outlive its connection. A new session must never
        // interpret a confirmation from the previous session as its own.
        let id = uuid::Uuid::new_v4().as_u64_pair().1;
        self.reviews.retain(|_, previous| previous.owner != review.owner);
        self.reviews.insert(id, review);
        Ok(Response::CloseReview(RemoteCloseReview { review: id, unsaved }))
    }

    /// Close the project the review `review` reviewed, as `how` says; the review is used
    /// up either way.
    pub(super) fn close_reviewed(&mut self, review: u64, how: ReviewedClose) -> LocalFuture<anyhow::Result<Response>> {
        let (ide, review) = (self.ide(), self.reviews.remove(&review));
        Box::pin(async move {
            let ide = ide?;
            let review = review.ok_or_else(|| anyhow::anyhow!("That review of unsaved files is gone: review them again"))?;
            match how {
                ReviewedClose::Save => Ide::save_and_close(&ide, &review).await?,
                ReviewedClose::Discard => ide.update(|ide| ide.close_reviewed(&review, CloseDecision::Discard))?,
            }
            Ok(Response::Reply(Reply::Done))
        })
    }

    pub(super) fn open_project(&self, path: PathBuf) -> anyhow::Result<Response> {
        let ide = self.ide()?;
        let opened = ide.update(|ide| ide.add_project(path))?;
        Ok(Response::Project(ide.read().projects()[opened.index].info()))
    }

    pub(super) fn create_project(&self, kind: &str, values: &FormValues) -> anyhow::Result<Response> {
        let ide = self.ide()?;
        let opened = ide.update(|ide| ide.add_created_project(kind, values))?;
        Ok(Response::Project(ide.read().projects()[opened.index].info()))
    }

    /// The client's window shows the project at `path` now.
    pub(super) fn project_shown(&self, path: &Path) -> anyhow::Result<Response> {
        let ide = self.ide()?;
        let ix = self.project_index(&ide, path)?;
        ide.update(|ide| ide.shown_in_window(self.frontend, ix))?;
        Ok(Response::Reply(Reply::Done))
    }

    /// Move the project at `path` to index `to` of the projects of this machine.
    pub(super) fn move_project(&self, path: &Path, to: usize) -> anyhow::Result<Response> {
        let ide = self.ide()?;
        let ix = self.project_index(&ide, path)?;
        ide.update(|ide| ide.move_among_own(ix, to))?;
        Ok(Response::Reply(Reply::Done))
    }

    pub(super) fn edit_form(&self, path: &Path) -> anyhow::Result<Response> {
        let ide = self.ide()?;
        let ix = self.project_index(&ide, path)?;
        let form = ide.read().local_edit_form(ix)?;
        Ok(Response::Form(form))
    }

    /// Change the project at `path` to `values`; it opens again with them, so the client
    /// is told its workspace closed before it hears the answer.
    pub(super) fn edit_project(&mut self, path: &Path, values: &FormValues) -> anyhow::Result<Response> {
        let ide = self.ide()?;
        let ix = self.project_index(&ide, path)?;
        ide.update(|ide| ide.edit_local_project(ix, values))?;
        self.drop_closed(false);
        Ok(Response::Reply(Reply::Done))
    }

    /// Where the project of this machine at `path` is in the list.
    pub(super) fn project_index(&self, ide: &Model<Ide>, path: &Path) -> anyhow::Result<usize> {
        ide.read().index_here(path).ok_or_else(|| anyhow::anyhow!("No project {} is open there", path.display()))
    }

    pub(super) fn list_directory(&self, path: Option<PathBuf>) -> anyhow::Result<Response> {
        let ide = self.ide()?;
        let listing = list_directory(ide.read().plugins(), path)?;
        Ok(Response::Directory(listing))
    }

    /// Create a folder named `name` in the folder `parent` here.
    pub(super) fn create_folder(&self, parent: &Path, name: &str) -> anyhow::Result<Response> {
        let folder = create_folder(parent, name)?;
        self.list_directory(Some(folder))
    }

    /// Try `values` of the creation form of `kind` here.
    pub(super) fn test_form(&self, kind: &str, values: &FormValues) -> LocalFuture<anyhow::Result<Response>> {
        let trying = self.ide().map(|ide| ide.read().test_form(None, kind, values));
        Box::pin(async move { trying?.await.map(Response::Tested) })
    }
}
