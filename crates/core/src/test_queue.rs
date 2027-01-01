//! The machine's queue for test runs: all its projects' runs take turns in it, so that
//! agents who test at the same moment do not load the machine together.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use smol::channel::{Receiver, Sender, bounded};

/// How many runs go on at once.
const AT_ONCE: usize = 1;

/// The queue, shared by the workspaces of one engine.
#[derive(Clone, Default)]
pub(crate) struct TestQueue(Rc<RefCell<Line>>);

/// Who waits and who runs.
#[derive(Default)]
struct Line {
    last_ticket: u64,
    /// In the order they came.
    waiting: VecDeque<Waiting>,
    running: Vec<Running>,
}

struct Waiting {
    ticket: u64,
    dir: PathBuf,
    call: Sender<()>,
}

struct Running {
    ticket: u64,
    dir: PathBuf,
}

/// A run's place in the queue, then its turn, which ends when this is dropped.
pub(crate) struct Turn {
    ticket: u64,
    queue: TestQueue,
}

impl TestQueue {
    /// Queue a run in the folder `dir`. The receiver hears once when its turn comes.
    pub(crate) fn enter(&self, dir: &Path) -> (Turn, Receiver<()>) {
        let (call, called) = bounded(1);
        let ticket = {
            let mut line = self.0.borrow_mut();
            line.last_ticket += 1;
            let ticket = line.last_ticket;
            line.waiting.push_back(Waiting { ticket, dir: dir.to_path_buf(), call });
            line.advance(AT_ONCE);
            ticket
        };
        (Turn { ticket, queue: self.clone() }, called)
    }
}

impl Line {
    /// Call those whose turn it is, `at_once` of them running at most, and never two in
    /// one folder: they would build over each other.
    fn advance(&mut self, at_once: usize) {
        while self.running.len() < at_once {
            let free = self.waiting.iter().position(|waiting| self.running.iter().all(|running| running.dir != waiting.dir));
            let Some(next) = free.and_then(|ix| self.waiting.remove(ix)) else {
                return;
            };
            let _ = next.call.try_send(());
            self.running.push(Running { ticket: next.ticket, dir: next.dir });
        }
    }

    /// `ticket` no longer waits, or no longer runs.
    fn leave(&mut self, ticket: u64) {
        self.waiting.retain(|waiting| waiting.ticket != ticket);
        self.running.retain(|running| running.ticket != ticket);
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut line = self.queue.0.borrow_mut();
        line.leave(self.ticket);
        line.advance(AT_ONCE);
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use smol::channel::bounded;

    use super::{Line, TestQueue, Waiting};

    #[test]
    fn runs_take_turns_in_the_order_they_came() {
        let queue = TestQueue::default();
        let (first, first_called) = queue.enter(Path::new("/a"));
        let (second, second_called) = queue.enter(Path::new("/b"));
        let (_third, third_called) = queue.enter(Path::new("/a"));
        assert!(first_called.try_recv().is_ok());
        assert!(second_called.try_recv().is_err());

        drop(second);
        assert!(third_called.try_recv().is_err());
        drop(first);
        assert!(third_called.try_recv().is_ok());
    }

    #[test]
    fn two_runs_of_one_folder_never_go_on_together() {
        let mut line = Line::default();
        for (ticket, dir) in [(1, "/a"), (2, "/a"), (3, "/b")] {
            line.waiting.push_back(Waiting { ticket, dir: PathBuf::from(dir), call: bounded(1).0 });
        }
        line.advance(2);
        assert_eq!(line.running.iter().map(|running| running.ticket).collect::<Vec<_>>(), [1, 3]);
        line.leave(3);
        line.advance(2);
        assert_eq!(line.running.len(), 1);
        line.leave(1);
        line.advance(2);
        assert_eq!(line.running.iter().map(|running| running.ticket).collect::<Vec<_>>(), [2]);
    }
}
