//! What a client asks and what the answer holds, a [`Call`] for each request that only
//! asks. Each client sends it over its own connection; a request whose answer also
//! changes what the client keeps (attaching a workspace, opening a tunnel or a chat) is
//! no call.

use std::path::PathBuf;
use std::time::Duration;

use code_code_core::plugin::remote::{CallerChange, MachineChange, RemoteCloseReview, RemoteProjectInfo, ReviewedClose, SentTests};
use code_code_core::plugin::view::{Form, FormValues};
use code_code_core::plugin::{PreparedThread, ThreadChoices};
use code_code_core::sent_files::{FileList, Piece};
use serde_json::Value;

use crate::messages::{Listing, Request, Response};
use crate::version::{MACHINE_LOAD, OWN_UIS, Peer, THREADS};

/// A request, how long its answer may take and what the answer holds.
pub struct Call<T> {
    pub request: Request,
    pub wait: Wait,
    /// The protocol the machine must speak, and what for.
    needs: Option<(u32, &'static str)>,
    answer: fn(Response) -> anyhow::Result<T>,
}

/// How long the answer to a request may take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    /// The machine answers at once: one that does not has stopped answering.
    Quick,
    /// The machine does something first that may take a while (opening a project).
    Slow,
    /// The machine answers once what it runs has ended (a tool, trying a form).
    Unbounded,
}

impl Wait {
    /// How long a client waits that does not wait for longer.
    pub fn patience(self) -> Duration {
        match self {
            Wait::Quick => Duration::from_secs(30),
            Wait::Slow | Wait::Unbounded => Duration::from_secs(120),
        }
    }
}

impl<T> Call<T> {
    fn new(request: Request, wait: Wait, answer: fn(Response) -> anyhow::Result<T>) -> Self {
        Self { request, wait, needs: None, answer }
    }

    /// The call, for machines that speak protocol `since`: `doing` says what it is for.
    fn since(mut self, since: u32, doing: &'static str) -> Self {
        self.needs = Some((since, doing));
        self
    }

    /// Whether it depends on what the machine speaks ([`Self::ensure_spoken`]).
    pub fn is_versioned(&self) -> bool {
        self.needs.is_some()
    }

    /// Fail when `peer` is too old to answer.
    pub fn ensure_spoken(&self, peer: &Peer) -> anyhow::Result<()> {
        match self.needs {
            Some((since, doing)) => peer.ensure(since, doing),
            None => Ok(()),
        }
    }

    /// The request, and what reads the answer to it.
    pub fn split(self) -> (Request, fn(Response) -> anyhow::Result<T>) {
        (self.request, self.answer)
    }
}

/// An answer of another kind than the request asks for.
pub fn unexpected(response: &Response) -> anyhow::Error {
    anyhow::anyhow!("code-code there answered something else than asked: {response:?}")
}

/// What reads an answer of the kind `$kind`.
macro_rules! holding {
    ($kind:path) => {
        |response| match response {
            $kind(held) => Ok(held),
            other => Err(unexpected(&other)),
        }
    };
}

/// What reads an answer that only says the request was done.
fn done(response: Response) -> anyhow::Result<()> {
    match response {
        Response::Reply(_) => Ok(()),
        other => Err(unexpected(&other)),
    }
}

/// The projects of the machine's list.
pub fn list_projects() -> Call<Vec<RemoteProjectInfo>> {
    Call::new(Request::ListProjects, Wait::Quick, holding!(Response::Projects))
}

/// The projects of the machine's list, which says it again each time it changes.
pub fn watch_projects() -> Call<Vec<RemoteProjectInfo>> {
    Call::new(Request::WatchProjects, Wait::Quick, holding!(Response::Projects))
}

/// The names of the machines added there, which it says again each time they change.
pub fn watch_machines() -> Call<Vec<String>> {
    Call::new(Request::WatchMachines, Wait::Quick, holding!(Response::Machines))
}

/// Have the machine say how busy it is now and every half a minute from now on; asked again, it
/// measures again at once.
pub fn watch_load() -> Call<()> {
    Call::new(Request::WatchLoad, Wait::Quick, done).since(MACHINE_LOAD, "say how busy its machine is")
}

/// Have the machine say who connects to it, now and each time that changes.
pub fn watch_callers() -> Call<()> {
    Call::new(Request::WatchCallers, Wait::Quick, done)
}

/// Do what `change` says about one that connects to the machine.
pub fn change_callers(change: CallerChange) -> Call<()> {
    Call::new(Request::ChangeCallers { change }, Wait::Quick, done)
}

/// Have the machine say whether it is a test machine, now and each time that changes.
pub fn watch_test_machine() -> Call<()> {
    Call::new(Request::WatchTestMachine, Wait::Quick, done)
}

/// Make the machine a test machine, or no longer one.
pub fn set_test_machine(on: bool) -> Call<()> {
    Call::new(Request::SetTestMachine { on }, Wait::Quick, done)
}

/// Offer a test machine the files `files` lists, for the tests called `tests`: the hashes of
/// those it lacks.
pub fn offer_tests(tests: u64, files: FileList) -> Call<Vec<String>> {
    Call::new(Request::OfferTests { tests, files }, Wait::Slow, holding!(Response::MissingFiles))
}

/// Send `pieces` of the files offered for `tests`.
pub fn send_test_files(tests: u64, pieces: Vec<Piece>) -> Call<()> {
    Call::new(Request::SendTestFiles { tests, pieces: pieces.into_iter().map(Into::into).collect() }, Wait::Slow, done)
}

/// Run `sent` on the files offered for `tests`.
pub fn run_tests(tests: u64, sent: SentTests) -> Call<()> {
    Call::new(Request::RunTests { tests, sent }, Wait::Quick, done)
}

/// What is in the folder at `path` there, else in the home folder.
pub fn list_directory(path: Option<PathBuf>) -> Call<Listing> {
    Call::new(Request::ListDirectory { path }, Wait::Quick, holding!(Response::Directory))
}

/// Make a folder named `name` in the folder `parent` there: what is in the new one.
pub fn create_folder(parent: PathBuf, name: String) -> Call<Listing> {
    Call::new(Request::CreateFolder { parent, name }, Wait::Quick, holding!(Response::Directory))
}

/// The project at `path` there, added to that machine's list if need be.
pub fn open_project(path: PathBuf) -> Call<RemoteProjectInfo> {
    Call::new(Request::OpenProject { path }, Wait::Slow, holding!(Response::Project))
}

/// Close the project at `path` there, unless anything is unsaved in it.
pub fn close_project(path: PathBuf, discard: bool) -> Call<()> {
    Call::new(Request::CloseProject { path, discard }, Wait::Quick, done)
}

/// End the code-code there; one with anything unsaved only when `discard` says to throw it away.
pub fn stop(discard: bool) -> Call<()> {
    Call::new(Request::Stop { discard }, Wait::Quick, done).since(OWN_UIS, "stop from here")
}

/// Have the window of the UI that asks run the tools `tools` of that code-code, answer its
/// questions and show what its agents ask to be shown.
pub fn attach_window(tools: Vec<String>) -> Call<()> {
    Call::new(Request::AttachWindow { tools }, Wait::Quick, done).since(OWN_UIS, "be shown by a window")
}

/// Say that the user looks at the project at `path` in the window attached.
pub fn project_shown(path: PathBuf) -> Call<()> {
    Call::new(Request::ProjectShown { path }, Wait::Slow, done).since(OWN_UIS, "be shown by a window")
}

/// Move the project at `path` to index `to` of the projects of that code-code's machine.
pub fn move_project(path: PathBuf, to: usize) -> Call<()> {
    Call::new(Request::MoveProject { path, to }, Wait::Quick, done).since(OWN_UIS, "move its projects")
}

/// Change the machines that code-code added as `change` says.
pub fn change_machines(change: MachineChange) -> Call<()> {
    Call::new(Request::ChangeMachines { change }, Wait::Quick, done).since(OWN_UIS, "change its machines")
}

/// What the project at `path` there has unsaved in all its workspaces, reviewed there to
/// close it by ([`close_reviewed`]).
pub fn review_close(path: PathBuf) -> Call<RemoteCloseReview> {
    Call::new(Request::ReviewClose { path }, Wait::Quick, holding!(Response::CloseReview)).since(THREADS, "review a project before closing it")
}

/// Close the project the review `review` reviewed there, as `how` says.
pub fn close_reviewed(review: u64, how: ReviewedClose) -> Call<()> {
    Call::new(Request::CloseReviewed { review, how }, Wait::Unbounded, done).since(THREADS, "close a project as reviewed")
}

/// Try `values` of the creation form of `kind` there (connect to a SQL server from
/// there): what was found.
pub fn test_form(kind: String, values: FormValues) -> Call<String> {
    Call::new(Request::TestForm { kind, values }, Wait::Unbounded, holding!(Response::Tested))
}

/// Make a project of `kind` there from `values` of its creation form, added to that
/// machine's list.
pub fn create_project(kind: String, values: FormValues) -> Call<RemoteProjectInfo> {
    Call::new(Request::CreateProject { kind, values }, Wait::Slow, holding!(Response::Project))
}

/// The form that changes the project at `path` there, filled in with what it was made from.
pub fn edit_form(path: PathBuf) -> Call<Form> {
    Call::new(Request::EditForm { path }, Wait::Quick, holding!(Response::Form))
}

/// Change the project at `path` there to `values` of its edit form; it opens again there.
pub fn edit_project(path: PathBuf, values: FormValues) -> Call<()> {
    Call::new(Request::EditProject { path, values }, Wait::Slow, done)
}

/// Run MCP tool `name` there with `args`: what it answered.
pub fn tool(name: impl Into<String>, args: Value) -> Call<Value> {
    Call::new(Request::Tool { name: name.into(), args }, Wait::Unbounded, holding!(Response::Tool))
}

/// Run MCP tool `name` there on the workspace thread `thread_id` of the chat of the
/// project at `project_path` works in, while it still works there at `expected_revision`.
pub fn thread_tool(project_path: PathBuf, thread_id: String, expected_revision: u64, name: impl Into<String>, args: Value) -> Call<Value> {
    let request = Request::ThreadTool { project_path, thread_id, name: name.into(), args, expected_revision };
    Call::new(request, Wait::Unbounded, holding!(Response::Tool)).since(THREADS, "act on a chat thread's workspace")
}

/// The workspaces a new thread of the chat of the project at `project_path` there can
/// work in, as the project's plugin there offers them now.
pub fn thread_choices(project_path: PathBuf) -> Call<ThreadChoices> {
    Call::new(Request::ThreadChoices { project_path }, Wait::Unbounded, holding!(Response::ThreadChoices)).since(THREADS, "set up a chat thread's workspace")
}

/// The workspace of a person's new thread of the chat of the project at `project_path`
/// there, of the choice `choice`, set up there with `values` of its form.
pub fn configure_thread(project_path: PathBuf, choice: String, values: FormValues) -> Call<PreparedThread> {
    let request = Request::ConfigureThread { project_path, choice, values };
    Call::new(request, Wait::Unbounded, holding!(Response::PreparedThread)).since(THREADS, "set up a chat thread's workspace")
}
