//! The threads agents follow: those of any machine an agent of this machine's threads sent
//! work to, to be told when that work is done or needs an answer. The chat watches the
//! threads and tells the agents; the engine keeps who follows what, between sessions too,
//! and which machines' threads are watched meanwhile.

use std::collections::{BTreeMap, HashMap};

use smol::channel::{Receiver, Sender, unbounded};

use super::Ide;
use crate::state::{AwaitedTests, FollowedThread};

/// What the thread test runs are kept in is titled.
const TESTS: &str = "Tests";

/// What of following lasts only as long as the engine.
#[derive(Default)]
pub(super) struct Following {
    /// The machines whose threads are watched (this one for `None`), and where each watch
    /// hears of a thread to look at.
    watched: HashMap<Option<String>, Sender<String>>,
    /// The followed threads whose agent is waiting for them itself.
    attended: Vec<Attended>,
    /// The titles of the followed threads, by their machine and id, as their watches hear them.
    titles: HashMap<(Option<String>, String), String>,
}

/// A followed thread its follower waits for in a call of its own, which will answer it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attended {
    /// The thread whose agent waits.
    pub by: String,
    /// The machine of the thread it waits for; `None` for this one.
    pub machine: Option<String>,
    /// The thread it waits for.
    pub thread: String,
}

impl Ide {
    /// Every thread followed, by whom, the one followed last at the end.
    pub fn followed_threads(&self) -> Vec<FollowedThread> {
        self.state.borrow().followed_threads.clone()
    }

    /// Have `followed.by` be told of that thread when the work it sent there is done or
    /// needs an answer; saved.
    pub fn follow_thread(&mut self, followed: FollowedThread) {
        let (by, machine, thread) = (followed.by.clone(), followed.machine.clone(), followed.thread.clone());
        self.save_chats(|state| state.follow_thread(followed));
        self.look_at_thread(machine.as_deref(), &thread);
        self.look_at_thread(None, &by);
    }

    /// Tell `by` nothing more of `thread` of `machine` (this one for `None`); saved. Whether
    /// it followed it.
    pub fn unfollow_thread(&mut self, by: &str, machine: Option<&str>, thread: &str) -> bool {
        let followed = self.state.borrow().followed_threads.iter().any(|followed| followed.by == by && followed.is(machine, thread));
        if followed {
            self.save_chats(|state| drop(state.unfollow_thread(by, machine, thread)));
            if !self.state.borrow().followed_threads.iter().any(|followed| followed.is(machine, thread)) {
                self.following.titles.remove(&(machine.map(str::to_string), thread.to_string()));
            }
            self.look_at_thread(None, by);
        }
        followed
    }

    /// Remember that `by` was told of the approvals and questions `told` of `thread` of
    /// `machine`; saved.
    pub fn told_of_requests(&mut self, by: &str, machine: Option<&str>, thread: &str, told: Vec<String>) {
        self.save_chats(|state| {
            for followed in state.followed_threads.iter_mut().filter(|followed| followed.by == by && followed.is(machine, thread)) {
                followed.told = told.clone();
            }
        });
        self.look_at_thread(None, by);
    }

    /// The agents of this machine's threads that are woken once a thread they sent work to is
    /// done, with the titles of those threads: what they wait for when they rest. One told of
    /// an approval or a question there does not wait for that thread, as above. One that is
    /// woken once its test runs end waits for the thread those are kept in.
    pub fn waited_threads(&self) -> BTreeMap<String, Vec<String>> {
        let mut waited: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for followed in self.state.borrow().followed_threads.iter().filter(|followed| followed.told.is_empty()) {
            let title = self.following.titles.get(&(followed.machine.clone(), followed.thread.clone()));
            waited.entry(followed.by.clone()).or_default().push(title.cloned().unwrap_or_default());
        }
        for by in self.state.borrow().awaited_tests.iter().filter_map(|awaited| awaited.by.as_ref()) {
            let threads = waited.entry(by.clone()).or_default();
            // They are kept in one thread, however many they are.
            if !threads.iter().any(|title| title == TESTS) {
                threads.push(TESTS.to_string());
            }
        }
        waited
    }

    /// The test runs whose end an agent is woken for, the one asked for last at the end.
    pub fn awaited_tests(&self) -> Vec<AwaitedTests> {
        self.state.borrow().awaited_tests.clone()
    }

    /// Have `awaited.by` be told once that run ends; saved.
    pub fn await_tests(&mut self, awaited: AwaitedTests) {
        let by = awaited.by.clone();
        self.save_chats(|state| state.awaited_tests.push(awaited));
        if let Some(by) = by {
            self.look_at_thread(None, &by);
        }
    }

    /// The end of `run` was told to the agent that awaited it; saved.
    pub fn told_of_tests(&mut self, run: &str) {
        let Some(ix) = self.state.borrow().awaited_tests.iter().position(|awaited| awaited.run == run) else {
            return;
        };
        let by = self.state.borrow().awaited_tests[ix].by.clone();
        self.save_chats(|state| drop(state.awaited_tests.remove(ix)));
        if let Some(by) = by {
            self.look_at_thread(None, &by);
        }
    }

    /// Stop the test runs the agent of `thread` asked for, and those kept in it.
    pub fn stop_tests_of(&mut self, thread: &str) {
        let workspaces = self.loaded_here();
        for awaited in self.awaited_tests().into_iter().filter(|awaited| awaited.by.as_deref() == Some(thread) || awaited.kept_in == thread) {
            for workspace in &workspaces {
                workspace.update(|workspace| workspace.stop_test_run_named(&awaited.run));
            }
        }
    }

    /// The followed `thread` of `machine` is titled `title` now.
    pub fn title_followed(&mut self, machine: Option<&str>, thread: &str, title: &str) {
        let key = (machine.map(str::to_string), thread.to_string());
        if self.following.titles.get(&key).is_some_and(|known| known == title) {
            return;
        }
        self.following.titles.insert(key, title.to_string());
        let by: Vec<String> = self.followed_threads().into_iter().filter(|followed| followed.is(machine, thread)).map(|followed| followed.by).collect();
        for by in by {
            self.look_at_thread(None, &by);
        }
    }

    /// Whether `thread` of this machine waits for the work of a thread it started: its own
    /// is not done while its agent rests. One told of an approval or a question there
    /// waits no more until that is answered: the next move is its agent's. So does one whose
    /// test runs go on.
    pub fn waits_for_its_threads(&self, thread: &str) -> bool {
        let state = self.state.borrow();
        let runs_tests = state.awaited_tests.iter().any(|awaited| awaited.by.as_deref() == Some(thread));
        runs_tests || state.followed_threads.iter().any(|followed| followed.by == thread && followed.started && followed.told.is_empty())
    }

    /// The machine `name` is gone: nothing more is told of its threads.
    pub(super) fn unfollow_machine(&mut self, name: &str) {
        for followed in self.followed_threads().into_iter().filter(|followed| followed.machine.as_deref() == Some(name)) {
            self.unfollow_thread(&followed.by, followed.machine.as_deref(), &followed.thread);
        }
    }

    /// Watch the threads of `machine` (this one for `None`) from now on: where the watch
    /// hears of a thread to look at; `None` when they are watched already.
    pub fn watch_threads(&mut self, machine: Option<String>) -> Option<Receiver<String>> {
        if self.following.watched.contains_key(&machine) {
            return None;
        }
        let (sender, threads) = unbounded();
        self.following.watched.insert(machine, sender);
        Some(threads)
    }

    /// Say that the threads of `machine` are watched no more.
    pub fn end_watching_threads(&mut self, machine: Option<&str>) {
        self.following.watched.remove(&machine.map(str::to_string));
    }

    /// Have the watch of `machine`'s threads look at `thread`, when there is one.
    pub fn look_at_thread(&self, machine: Option<&str>, thread: &str) {
        if let Some(watch) = self.following.watched.get(&machine.map(str::to_string)) {
            let _ = watch.try_send(thread.to_string());
        }
    }

    /// Whether `attended.by` waits for that thread itself now.
    pub fn attends(&self, attended: &Attended) -> bool {
        self.following.attended.contains(attended)
    }

    /// Note that an agent waits for a thread itself, until [`Self::end_attending`].
    pub fn attend(&mut self, attended: Attended) {
        self.following.attended.push(attended);
    }

    /// Note that a wait [`Self::attend`] told of is over.
    pub fn end_attending(&mut self, attended: &Attended) {
        if let Some(ix) = self.following.attended.iter().position(|had| had == attended) {
            self.following.attended.swap_remove(ix);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Attended;
    use crate::Ide;
    use crate::plugin::Plugins;
    use crate::state::FollowedThread;

    #[test]
    fn a_watch_hears_of_the_threads_followed_and_of_their_followers() {
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let followed = FollowedThread { by: "lead".into(), machine: None, thread: "t1".into(), started: true, after_turn: None, told: Vec::new() };
        let heard = ide.update(|ide| ide.watch_threads(None)).unwrap();
        assert!(ide.update(|ide| ide.watch_threads(None)).is_none());

        ide.update(|ide| ide.follow_thread(followed));
        assert_eq!(heard.try_recv().as_deref(), Ok("t1"));
        assert!(ide.read().waits_for_its_threads("lead") && !ide.read().waits_for_its_threads("t1"));
        ide.update(|ide| ide.told_of_requests("lead", None, "t1", vec!["r1".into()]));
        assert_eq!(ide.read().followed_threads()[0].told, ["r1"]);
        assert!(!ide.read().waits_for_its_threads("lead"));

        assert!(!ide.update(|ide| ide.unfollow_thread("lead", Some("workpc"), "t1")));
        assert!(ide.update(|ide| ide.unfollow_thread("lead", None, "t1")));
        assert_eq!(heard.try_recv().as_deref(), Ok("lead"));
        assert!(ide.read().followed_threads().is_empty());

        ide.update(|ide| ide.end_watching_threads(None));
        assert!(ide.update(|ide| ide.watch_threads(None)).is_some());
    }

    #[test]
    fn agents_wait_for_the_threads_they_follow_by_title_until_told_of_them() {
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let heard = ide.update(|ide| ide.watch_threads(None)).unwrap();
        let follow = |machine: Option<&str>, thread: &str| {
            let followed = FollowedThread { by: "lead".into(), machine: machine.map(str::to_string), thread: thread.into(), started: true, after_turn: None, told: Vec::new() };
            ide.update(|ide| ide.follow_thread(followed));
        };
        let waited = || ide.read().waited_threads().remove("lead").unwrap_or_default();
        follow(None, "t1");
        follow(Some("workpc"), "t1");
        ide.update(|ide| ide.title_followed(Some("workpc"), "t1", "Build it there"));
        assert_eq!(waited(), ["", "Build it there"]);
        while heard.try_recv().is_ok() {}

        ide.update(|ide| ide.told_of_requests("lead", None, "t1", vec!["r1".into()]));
        assert_eq!(heard.try_recv().as_deref(), Ok("lead"), "this machine's watch says so to the host");
        assert_eq!(waited(), ["Build it there"], "the next move there is its own");
        ide.update(|ide| ide.unfollow_machine("workpc"));
        assert_eq!(heard.try_recv().as_deref(), Ok("lead"));
        assert!(waited().is_empty());
    }

    #[test]
    fn a_thread_is_attended_until_every_wait_for_it_ends() {
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let attended = Attended { by: "lead".into(), machine: None, thread: "t1".into() };
        ide.update(|ide| {
            ide.attend(attended.clone());
            ide.attend(attended.clone());
            ide.end_attending(&attended);
        });
        assert!(ide.read().attends(&attended));
        ide.update(|ide| ide.end_attending(&attended));
        assert!(!ide.read().attends(&attended));
    }
}
