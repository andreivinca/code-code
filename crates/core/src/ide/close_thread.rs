//! Closing the workspace of their own that threads of a project's chat work in, once the
//! chat closed them all: its terminals, its apps and its language server end, and its
//! files stay. A thread opened again has it loaded again. The project's original is
//! never closed so: the user and the other threads share it.

use super::{Ide, ProjectRef, WorkspaceKey};
use crate::runtime::{self, Model};
use crate::workspace::Workspace;

impl Ide {
    /// The workspace of its own that thread `thread` of the project `owner` works in,
    /// when it is loaded here.
    fn own_workspace(&self, owner: &ProjectRef, thread: &str) -> Option<(usize, WorkspaceKey, Model<Workspace>)> {
        let ix = self.index_of(owner).ok()?;
        let registry = &self.projects[ix].registry;
        let (key, _) = registry.assignment(thread)?;
        let workspace = registry.child(key)?.here()?.clone();
        Some((ix, key.clone(), workspace))
    }

    /// The threads working in the workspace of its own that `thread` of the project `owner`
    /// works in, besides it; `None` when it works in no such workspace loaded here.
    pub fn threads_beside(&self, owner: &ProjectRef, thread: &str) -> Option<Vec<String>> {
        let (ix, key, _) = self.own_workspace(owner, thread)?;
        Some(self.projects[ix].registry.threads_in(&key).filter(|other| *other != thread).map(str::to_string).collect())
    }

    /// What would end with the workspace of its own that `thread` of the project `owner`
    /// works in, for people: what runs in it, and the files unsaved in it.
    pub async fn work_of_thread(ide: &Model<Ide>, owner: &ProjectRef, thread: &str) -> Vec<String> {
        let work = ide.read().own_workspace(owner, thread).map(|(_, _, workspace)| workspace.read().work());
        match work {
            Some(work) => runtime::background(move || work.describe()).await,
            None => Vec::new(),
        }
    }

    /// End the workspace of its own that `thread` of the project `owner` works in, with
    /// what runs in it, throwing away what is unsaved.
    pub fn close_thread_workspace(&mut self, owner: &ProjectRef, thread: &str) {
        let Some((ix, key, workspace)) = self.own_workspace(owner, thread) else {
            return;
        };
        self.projects[ix].registry.remove_child(&key);
        workspace.update(Workspace::shutdown);
        self.persist();
        self.changed();
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future as _;
    use std::pin::pin;
    use std::task::{Context, Waker};
    use std::time::{Duration, Instant};

    use crate::ide::thread_workspaces::tests::{edit, id_of, in_checkout, opened, own_workspace, repository};
    use crate::ide::{Ide, ProjectRef};
    use crate::plugin::Plugins;
    use crate::runtime::{self, Model};
    use crate::testing::Scratch;
    use crate::workspace::WorkspaceState as _;

    fn work(ide: &Model<Ide>, owner: &ProjectRef, thread: &str) -> Vec<String> {
        runtime::block_on(Ide::work_of_thread(ide, owner, thread))
    }

    #[test]
    fn a_threads_own_workspace_ends_with_what_runs_in_it_and_loads_again() {
        let scratch = Scratch::new("close-thread");
        let (app, checkout) = repository(&scratch);
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let (ix, path) = opened(&ide, &app);
        let owner = ide.read().projects()[ix].reference();
        let original = ide.update(|ide| ide.loaded_workspace(ix)).unwrap();
        let binding = in_checkout("t1", &path, &checkout, 1);
        let own = own_workspace(&ide, &binding).unwrap();
        own_workspace(&ide, &in_checkout("t2", &path, &checkout, 1)).unwrap();
        assert_eq!(ide.read().threads_beside(&owner, "t1"), Some(vec!["t2".to_string()]));
        assert_eq!(ide.read().threads_beside(&owner, "another"), None);

        edit(&own, &checkout.worktree.join("app").join("lib.rs"));
        assert!(work(&ide, &owner, "t1").iter().any(|line| line.contains("lib.rs")));

        ide.update(|ide| ide.close_thread_workspace(&owner, "t1"));
        assert!(own.read().terminals().iter().all(|terminal| terminal.process().is_none()));
        assert_eq!(ide.read().loaded_here().len(), 1);
        assert_eq!(id_of(&ide.read().loaded_here()[0]), id_of(&original));
        assert!(work(&ide, &owner, "t1").is_empty());
        let again = own_workspace(&ide, &binding).unwrap();
        assert_ne!(id_of(&again), id_of(&own));
        assert_eq!(again.read().dirty_count(), 0);
    }

    #[test]
    fn a_workspace_asked_for_before_it_was_closed_stays_closed() {
        let scratch = Scratch::new("close-while-opening");
        let (app, checkout) = repository(&scratch);
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let (ix, path) = opened(&ide, &app);
        let owner = ide.read().projects()[ix].reference();
        let binding = in_checkout("t1", &path, &checkout, 1);
        own_workspace(&ide, &binding).unwrap();
        let loaded = ide.read().loaded_here().len();

        let mut opening = pin!(Ide::thread_workspace(&ide, binding.clone()));
        assert!(opening.as_mut().poll(&mut Context::from_waker(Waker::noop())).is_pending());
        ide.update(|ide| ide.close_thread_workspace(&owner, "t1"));
        let Err(error) = runtime::block_on(opening) else {
            panic!("the workspace opened again");
        };
        assert!(error.to_string().contains("closed meanwhile"), "{error:#}");
        assert_eq!(ide.read().loaded_here().len(), loaded - 1);
        own_workspace(&ide, &binding).unwrap();
    }

    #[test]
    fn an_idle_shell_is_no_work_and_a_command_in_it_is() {
        let scratch = Scratch::new("shell-work");
        let (app, checkout) = repository(&scratch);
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let (ix, path) = opened(&ide, &app);
        let owner = ide.read().projects()[ix].reference();
        let own = own_workspace(&ide, &in_checkout("t1", &path, &checkout, 1)).unwrap();
        let until = |busy: bool| {
            let deadline = Instant::now() + Duration::from_secs(20);
            while work(&ide, &owner, "t1").is_empty() == busy {
                assert!(Instant::now() < deadline, "the shell never was {}", if busy { "busy" } else { "idle" });
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        until(false);
        let command = match cfg!(windows) {
            true => "ping -n 60 127.0.0.1",
            false => "sleep 60",
        };
        own.read().terminals()[0].execute_command(command).unwrap();
        until(true);
        ide.update(|ide| ide.close_thread_workspace(&owner, "t1"));
        until(false);
    }
}
