//! Tests sent to the machine to run there: the files it is offered, and what it says of the run.

use std::rc::Rc;

use code_code_core::plugin::remote::{OfferedTests, SentTests, TestsHeard, TestsThere};
use code_code_core::runtime::LocalFuture;
use code_code_core::sent_files::{FileList, Piece};
use code_code_remote_protocol::{Request, calls};
use smol::channel::{Receiver, unbounded};

use super::Host;

/// Tests offered to a machine, or running there.
struct Sent {
    host: Rc<Host>,
    /// What they are called between the two.
    tests: u64,
}

impl Host {
    /// Offer the machine the files `list` lists, to run tests on.
    pub(crate) async fn offer_tests(self: &Rc<Self>, list: FileList) -> anyhow::Result<OfferedTests> {
        let tests = self.next_tests.get();
        self.next_tests.set(tests + 1);
        // Made first, so that an offer given up on the way ends there too.
        let sent = Sent { host: self.clone(), tests };
        let missing = self.call(calls::offer_tests(tests, list)).await?;
        Ok(OfferedTests { missing, tests: Rc::new(sent) })
    }

    /// The machine says `heard` of `tests`.
    pub(super) fn on_tests_heard(&self, tests: u64, heard: Vec<TestsHeard>) {
        if let Some(to) = self.tests.borrow().get(&tests) {
            for heard in heard {
                let _ = to.try_send(heard);
            }
        }
    }
}

impl TestsThere for Sent {
    fn send(&self, pieces: Vec<Piece>) -> LocalFuture<anyhow::Result<()>> {
        let (host, tests) = (self.host.clone(), self.tests);
        Box::pin(async move { host.call(calls::send_test_files(tests, pieces)).await })
    }

    fn run(&self, sent: SentTests) -> LocalFuture<anyhow::Result<Receiver<TestsHeard>>> {
        let (host, tests) = (self.host.clone(), self.tests);
        let (to, heard) = unbounded();
        host.tests.borrow_mut().insert(tests, to);
        Box::pin(async move {
            host.call(calls::run_tests(tests, sent)).await?;
            Ok(heard)
        })
    }
}

impl Drop for Sent {
    fn drop(&mut self) {
        self.host.tests.borrow_mut().remove(&self.tests);
        if !self.host.has_ended() {
            self.host.request(Request::EndTests { tests: self.tests });
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::time::Duration;

    use code_code_core::Ide;
    use code_code_core::events::TestRunId;
    use code_code_core::plugin::Plugins;
    use code_code_core::plugin::remote::{Caller, MachineChange};
    use code_code_core::runtime::{self, Model};
    use code_code_core::testing::{Scratch, git};
    use code_code_core::workspace::{TestMachine, TestRunEnd, TestRunState, Workspace};
    use code_code_remote_protocol::machines::PLUGIN;
    use serde_json::json;

    use super::super::tests::There;
    use crate::RemoteCodeCodePlugin;
    use crate::hosts::Hosts;

    /// The code-code that has tests to run, with a folder open as its project.
    struct Asking {
        ide: Model<Ide>,
        hosts: Hosts,
        workspace: Model<Workspace>,
        project: PathBuf,
        files: Scratch,
    }

    impl Asking {
        /// One whose project is the folder `project` of its files.
        fn new(name: &str, project: &str) -> Self {
            let plugin = RemoteCodeCodePlugin::of(laptop());
            let hosts = plugin.hosts.clone();
            let ide = Ide::in_memory(Plugins::new(Vec::new(), vec![Box::new(plugin)]));
            let files = Scratch::new(name);
            let project = files.0.join(project);
            fs::create_dir_all(&project).unwrap();
            let opened = ide.update(|ide| ide.open_project(project.clone())).unwrap();
            let workspace = ide.update(|ide| ide.loaded_workspace(opened.index)).unwrap();
            Self { ide, hosts, workspace, project, files }
        }

        /// Reach `there` as `machine`, one of the machines of this one from now on.
        fn reach(&self, there: &There, machine: &str) {
            let events = self.ide.read().events().clone();
            self.hosts.reach_by(machine, there.connected_by(&laptop(), machine, there.tools(), events));
            if self.ide.read().machine(machine).is_none() {
                self.ide.update(|ide| ide.change_machines(added(machine))).unwrap();
            }
            self.ide.read().machine(machine).unwrap().connect();
        }

        fn run(&self, machine: &str, command: &str) -> TestRunId {
            let reaching = self.ide.read().reach(machine);
            self.workspace.update(|workspace| workspace.run_tests_on(Some(command), TestMachine { name: machine.to_string(), reaching })).unwrap()
        }

        fn state(&self, id: TestRunId) -> TestRunState {
            self.workspace.read().test_run(id).unwrap().state().clone()
        }

        /// How run `id` ended, and what it printed, once it did.
        async fn ended(&self, id: TestRunId) -> (TestRunEnd, String) {
            until("the run ended", || self.state(id).has_ended()).await;
            let workspace = self.workspace.read();
            let run = workspace.test_run(id).unwrap();
            (run.end().unwrap().clone(), run.output().to_string())
        }
    }

    fn laptop() -> Caller {
        Caller { identity: Some("laptop".into()), ..Caller::named("me@laptop") }
    }

    fn added(machine: &str) -> MachineChange {
        MachineChange::Add { plugin: PLUGIN.into(), saved: json!({ "host": machine }) }
    }

    /// The machine there, which runs tests for others, with its copies in a folder of their own.
    fn test_machine(name: &str) -> (There, Scratch) {
        let (there, copies) = (There::new(name), Scratch::new(name));
        there.ide.update(|ide| {
            ide.keep_test_copies_in(copies.0.clone());
            drop(ide.set_test_machine(None, true));
        });
        (there, copies)
    }

    async fn until(what: &str, done: impl Fn() -> bool) {
        for _ in 0..1000 {
            if done() {
                return;
            }
            runtime::sleep(Duration::from_millis(10)).await;
        }
        panic!("{what}: it never came");
    }

    #[test]
    fn tests_run_there_on_a_copy_of_the_files_that_is_a_project_there_until_it_is_closed() {
        let (there, copies) = test_machine("sent-tests");
        let asking = Asking::new("asks-for-tests", "shop");
        fs::write(asking.project.join("greeting"), "hello").unwrap();
        runtime::block_on(async {
            asking.reach(&there, "box");
            until("the machine says what it is", || asking.ide.read().is_test_machine(Some("box")) == Some(true)).await;
            assert_eq!(asking.ide.read().test_machines_of(None).iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["box"]);

            let (end, output) = asking.ended(asking.run("box", "cat greeting; echo; echo built > left; pwd; exit 3")).await;
            assert_eq!(end, TestRunEnd::Failed(Some(3)));
            assert_eq!(output, format!("hello\n{}\n", asking.project.display()), "the folder there is said as the one here");

            let info = there.ide.read().projects()[1].info();
            let of = info.tests_of.unwrap();
            assert_eq!((info.name.as_str(), of.computer.as_str(), of.root), ("shop", "me@laptop", asking.project.display().to_string()));
            assert!(info.path.starts_with(&copies.0));

            fs::write(asking.project.join("greeting"), "changed").unwrap();
            let (end, output) = asking.ended(asking.run("box", "cat greeting left")).await;
            assert_eq!((end, output.as_str()), (TestRunEnd::Passed, "changedbuilt\n"), "what a run left is there for the next");
            assert_eq!(there.ide.read().projects().len(), 2);

            there.ide.update(|ide| ide.close_local_project(1, false)).unwrap();
            until("the copy is gone", || !info.path.exists()).await;

            there.ide.update(|ide| drop(ide.set_test_machine(None, false)));
            let (end, _) = asking.ended(asking.run("box", "true")).await;
            assert!(matches!(&end, TestRunEnd::NotStarted(reason) if reason.contains("runs no tests")), "{end:?}");
        });
    }

    #[test]
    fn the_copy_a_run_left_there_is_deleted_from_here_and_made_again_by_the_next_run() {
        let (there, copies) = test_machine("freed-tests");
        let asking = Asking::new("frees-tests", "shop");
        fs::write(asking.project.join("greeting"), "hello").unwrap();
        runtime::block_on(async {
            asking.reach(&there, "box");
            let leaves_copy = || asking.workspace.read().test_run_summaries().iter().map(|run| run.leaves_copy).collect::<Vec<_>>();
            let keeps_files = || fs::read_dir(copies.0.join("copies")).unwrap().next().is_some() || fs::read_dir(copies.0.join("contents")).unwrap().next().is_some();
            let free = async || {
                let root = asking.workspace.update(|workspace| workspace.forget_test_copy("box"))?;
                Ide::delete_copy_on(&asking.ide, "box", &root).await
            };
            assert!(free().await.is_err(), "nothing ran there");

            let going_on = asking.run("box", "echo begun; sleep 60");
            until("it runs", || asking.workspace.read().test_run(going_on).unwrap().output() == "begun\n").await;
            assert_eq!(leaves_copy(), [false]);
            assert!(free().await.is_err(), "a run uses it");
            asking.workspace.update(|workspace| workspace.stop_test_run(going_on)).unwrap();
            assert_eq!(leaves_copy(), [true]);

            free().await.unwrap();
            assert_eq!(leaves_copy(), [false]);
            assert_eq!(there.ide.read().projects().len(), 1);
            until("its files are gone", || !keeps_files()).await;

            let (end, output) = asking.ended(asking.run("box", "cat greeting")).await;
            assert_eq!((end, output.as_str()), (TestRunEnd::Passed, "hello\n"));
            assert_eq!(asking.workspace.read().machines_with_copies(), ["box"]);

            there.ide.update(|ide| ide.close_local_project(1, false)).unwrap();
            until("it is listed here no more", || asking.ide.read().projects().iter().all(|project| !project.is_on(Some("box")) || project.info().tests_of.is_none())).await;
            free().await.expect("one deleted there is gone already");
        });
    }

    #[test]
    fn a_run_there_stops_with_the_one_here_and_is_interrupted_with_the_connection() {
        let (there, _copies) = test_machine("stopped-tests");
        let asking = Asking::new("stops-tests", "shop");
        runtime::block_on(async {
            asking.reach(&there, "box");
            let first = asking.run("box", "echo begun; sleep 60");
            let begun = |id| asking.workspace.read().test_run(id).unwrap().output() == "begun\n";
            until("it runs", || begun(first)).await;
            let second = asking.run("box", "echo begun; sleep 60");
            until("the next waits", || asking.workspace.read().test_run_summaries()[1].before == 1).await;
            assert_eq!(asking.state(second), TestRunState::Queued);

            asking.workspace.update(|workspace| workspace.stop_test_run(first)).unwrap();
            until("the next runs", || begun(second)).await;
            let copy = there.ide.update(|ide| ide.loaded_workspace(1)).unwrap();
            let ends = || copy.read().test_runs().iter().map(|run| run.end().cloned()).collect::<Vec<_>>();
            assert_eq!(ends(), [Some(TestRunEnd::Stopped), None]);

            asking.ide.update(|ide| ide.disconnect_machine("box")).unwrap();
            let (end, _) = asking.ended(second).await;
            assert!(matches!(end, TestRunEnd::Interrupted(_)), "{end:?}");
            // The connection of this process ends with the next one in its place.
            asking.reach(&there, "box");
            until("it stops there", || ends()[1] == Some(TestRunEnd::Stopped)).await;
        });
    }

    #[test]
    fn a_projects_tests_stay_on_their_machine_until_it_is_a_test_machine_no_more_or_removed() {
        let (there, _copies) = test_machine("left-tests");
        let asking = Asking::new("leaves-tests", "shop");
        let id = asking.workspace.read().id();
        let chosen = || asking.workspace.read().test_machine();
        let choose = |machine: &str| asking.ide.update(|ide| ide.choose_test_machine(id, Some(machine.into())));
        let says = |is_one| asking.ide.read().is_test_machine(Some("box")) == Some(is_one);
        runtime::block_on(async {
            asking.reach(&there, "box");
            until("the machine says what it is", || says(true)).await;
            choose("box").unwrap();
            asking.ide.update(|ide| ide.disconnect_machine("box")).unwrap();
            assert_eq!(chosen().as_deref(), Some("box"), "one that is not reached is still there");

            asking.reach(&there, "box");
            until("the machine is back", || says(true)).await;
            there.ide.update(|ide| drop(ide.set_test_machine(None, false)));
            until("its own machine runs them", || chosen().is_none()).await;
            assert!(choose("box").is_err());

            there.ide.update(|ide| drop(ide.set_test_machine(None, true)));
            until("it is one again", || says(true)).await;
            choose("box").unwrap();
            asking.ide.update(|ide| ide.change_machines(MachineChange::Edit { was: "box".into(), plugin: PLUGIN.into(), saved: json!({ "host": "tower" }) })).unwrap();
            assert_eq!(chosen().as_deref(), Some("tower"));
            asking.ide.update(|ide| ide.change_machines(MachineChange::Remove { name: "tower".into() })).unwrap();
            assert_eq!(chosen(), None);
        });
    }

    #[test]
    fn a_projects_tests_leave_a_machine_removed_where_it_was_added_even_while_that_was_not_reached() {
        let between = There::new("removes-box");
        let asking = Asking::new("leaves-nested", "shop");
        let id = asking.workspace.read().id();
        let chosen = || asking.workspace.read().test_machine();
        let choose = |machine: &str| asking.ide.update(|ide| ide.choose_test_machine(id, Some(machine.into()))).unwrap();
        runtime::block_on(async {
            between.ide.update(|ide| ide.change_machines(added("box"))).unwrap();
            asking.ide.update(|ide| ide.change_machines(added("workpc"))).unwrap();
            choose("workpc/gone");
            assert_eq!(chosen().as_deref(), Some("workpc/gone"), "the machine between has not said what it added");
            asking.reach(&between, "workpc");
            until("the list says that it is gone", || chosen().is_none()).await;

            choose("workpc/box/deep");
            between.ide.update(|ide| ide.change_machines(MachineChange::Remove { name: "box".into() })).unwrap();
            until("the one it was reached through is gone", || chosen().is_none()).await;
        });
    }

    #[test]
    fn a_machine_of_a_machine_runs_the_tests_of_a_checkout_as_it_is() {
        let (between, (there, _copies)) = (There::new("between"), test_machine("nested-tests"));
        let asking = Asking::new("checkout", "app");
        let files = &asking.files.0;
        git(files, &["init", "-b", "feature"]);
        for (path, text) in [(".gitignore", "secret"), ("shared", "shared"), ("app/own", "committed")] {
            fs::write(files.join(path), text).unwrap();
        }
        git(files, &["add", "."]);
        git(files, &["commit", "-m", "all"]);
        fs::write(files.join("app/own"), "changed").unwrap();
        fs::write(files.join("app/secret"), "secret").unwrap();
        runtime::block_on(async {
            between.ide.update(|ide| ide.change_machines(added("box"))).unwrap();
            asking.reach(&between, "workpc");
            let chosen = asking.workspace.read().id();
            asking.ide.update(|ide| ide.choose_test_machine(chosen, Some("workpc/box".into()))).expect("one not known yet is chosen");
            assert!(asking.ide.update(|ide| ide.choose_test_machine(chosen, Some("homepc/box".into()))).is_err());
            until("the machine added there is listed here", || asking.ide.read().machine("workpc/box").is_some()).await;
            asking.reach(&there, "workpc/box");

            let (end, output) = asking.ended(asking.run("workpc/box", "cat ../shared own; ls")).await;
            assert_eq!((end, output.as_str()), (TestRunEnd::Passed, "sharedchangedown\n"));
            let info = there.ide.read().projects()[1].info();
            assert_eq!((info.name.as_str(), info.detail.as_str()), ("app", "feature"));
            assert_eq!(asking.ide.read().test_machines_of(Some("workpc")).iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["box"]);
        });
    }
}
