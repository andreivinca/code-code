//! The workspaces the threads of this machine's chats work in, as a client asks for them.

use std::path::{Path, PathBuf};

use code_code_core::Ide;
use code_code_core::ide::ThreadBinding;
use code_code_core::paths::same_path;
use code_code_core::plugin::view::FormValues;
use code_code_core::runtime::LocalFuture;
use code_code_remote_protocol::Response;
use serde_json::Value;

use super::{FindingWorkspace, Session};

impl Session {
    /// What the chat's host here keeps of thread `thread`, which must work in a
    /// workspace of the project at `path`, open here, where it worked at revision
    /// `expected`. Only the host decides where the thread works.
    pub(super) fn binding_of(&self, path: &Path, thread: String, expected: u64) -> LocalFuture<anyhow::Result<ThreadBinding>> {
        let open = self.ide().and_then(|ide| self.project_index(&ide, path));
        let path = path.to_path_buf();
        let lookup = self.tools.thread_binding(thread.clone());
        Box::pin(async move {
            open?;
            let binding = lookup.await.map_err(anyhow::Error::msg)?;
            let binding = binding.ok_or_else(|| anyhow::anyhow!("Thread {thread} works in no project's workspace"))?;
            anyhow::ensure!(same_path(&binding.project, &path), "Thread {thread} was made for {}, not {}", binding.project.display(), path.display());
            anyhow::ensure!(binding.revision == expected, "Thread {thread} works elsewhere since (revision {}, not {expected}): look again where it works", binding.revision);
            Ok(binding)
        })
    }

    /// The workspace of the project at `path` that `thread` works in, as
    /// [`Self::binding_of`] finds where, opened if need be.
    pub(super) fn thread_workspace(&self, path: &Path, thread: String, expected: u64) -> FindingWorkspace {
        let (found, ide) = (self.binding_of(path, thread, expected), self.ide());
        Box::pin(async move {
            let binding = found.await?;
            Ide::thread_workspace(&ide?, binding).await
        })
    }

    /// The workspaces a new thread of the chat of the project at `path`, open here, can
    /// work in, as its plugin offers them now.
    pub(super) fn thread_choices(&self, path: PathBuf) -> LocalFuture<anyhow::Result<Response>> {
        let listing = self.tools.thread_choices(path.clone());
        self.of_open_project(&path, Box::pin(async move { listing.await.map(Response::ThreadChoices) }))
    }

    /// The workspace of a person's new thread of the chat of the project at `path`,
    /// open here, of the choice `choice`, checked and set up with `values` of its form.
    pub(super) fn configure_thread(&self, path: PathBuf, choice: String, values: FormValues) -> LocalFuture<anyhow::Result<Response>> {
        let configuring = self.tools.configure_thread(path.clone(), choice, values);
        self.of_open_project(&path, Box::pin(async move { configuring.await.map(Response::PreparedThread) }))
    }

    /// What `answering` answers of the project at `path`, unless it is not open here.
    fn of_open_project(&self, path: &Path, answering: LocalFuture<Result<Response, String>>) -> LocalFuture<anyhow::Result<Response>> {
        let open = self.ide().and_then(|ide| self.project_index(&ide, path));
        Box::pin(async move {
            open?;
            answering.await.map_err(anyhow::Error::msg)
        })
    }

    /// Run agents' tool `name` with `args` on the workspace thread `thread` of the chat of
    /// the project at `path` works in, as of revision `expected`.
    pub(super) fn thread_tool(&self, path: &Path, thread: String, expected: u64, name: String, args: Value) -> LocalFuture<anyhow::Result<Response>> {
        let (found, tools) = (self.binding_of(path, thread, expected), self.tools.clone());
        Box::pin(async move {
            let binding = found.await?;
            tools.call_in_thread(binding, name, args).await.map(Response::Tool).map_err(anyhow::Error::msg)
        })
    }
}
