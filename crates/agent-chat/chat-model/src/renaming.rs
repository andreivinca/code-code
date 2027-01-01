//! Renaming threads: a thread has its new title in the chat that asked for it at once, before
//! its host answers.

use loft_protocol::{Thread, ThreadId};

/// The title a thread called `current` gets when its user typed `typed` for it; `None` when
/// that is nothing, or the same.
pub fn new_title(current: &str, typed: &str) -> Option<String> {
    let typed = typed.trim();
    (!typed.is_empty() && typed != current).then(|| typed.to_owned())
}

/// A rename a chat asked of its host.
struct Rename {
    thread: ThreadId,
    /// The title the thread had here when it was asked for.
    before: String,
    title: String,
}

impl Rename {
    /// Have the thread, when it is among `threads` with the title `from`, be called `to`.
    fn retitle(&self, threads: &mut [Thread], from: &str, to: &str) {
        if let Some(thread) = threads.iter_mut().find(|thread| thread.id == self.thread && thread.title == from) {
            thread.title = to.to_owned();
        }
    }
}

/// The renames a chat asked for that have no answer yet, in the order asked.
#[derive(Default)]
pub struct Renames(Vec<Rename>);

impl Renames {
    /// `thread`, one of `threads`, is to be called `title`, and is from now on; not when that
    /// is empty, which a host refuses.
    pub fn start(&mut self, threads: &mut [Thread], thread: &ThreadId, title: &str) {
        let Some(renamed) = threads.iter_mut().find(|renamed| renamed.id == *thread && !title.trim().is_empty()) else {
            return;
        };
        let title = title.trim().to_owned();
        let before = std::mem::replace(&mut renamed.title, title.clone());
        self.0.push(Rename { thread: thread.clone(), before, title });
    }

    /// The host told `threads` again, perhaps from before it heard of the renames.
    pub fn keep(&self, threads: &mut [Thread]) {
        for rename in &self.0 {
            rename.retitle(threads, &rename.before, &rename.title);
        }
    }

    /// The first rename asked for of `thread` was answered: the host took the title, or
    /// `threads` have the one before again.
    pub fn answered(&mut self, threads: &mut [Thread], thread: &ThreadId, taken: bool) {
        let Some(ix) = self.0.iter().position(|rename| rename.thread == *thread) else {
            return;
        };
        let rename = self.0.remove(ix);
        if !taken {
            rename.retitle(threads, &rename.title, &rename.before);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn threads(titles: &[&str]) -> Vec<Thread> {
        let thread = |(ix, title): (usize, &&str)| {
            serde_json::from_value(serde_json::json!({
                "id": ix.to_string(), "project_id": "p", "title": title, "harness": "claude", "cwd": "/src",
                "status": "idle", "created_at_ms": 0, "updated_at_ms": 0,
            }))
            .unwrap()
        };
        titles.iter().enumerate().map(thread).collect()
    }

    fn titles(threads: &[Thread]) -> Vec<&str> {
        threads.iter().map(|thread| thread.title.as_str()).collect()
    }

    #[test]
    fn a_thread_has_its_new_title_before_the_host_took_it() {
        let id = ThreadId("0".into());
        let mut renames = Renames::default();
        let mut listed = threads(&["Old", "Old"]);
        renames.start(&mut listed, &id, "New");
        assert_eq!(titles(&listed), ["New", "Old"]);

        let mut told = threads(&["Old", "Old"]);
        renames.keep(&mut told);
        assert_eq!(titles(&told), ["New", "Old"], "the host told the thread from before the rename");
        renames.answered(&mut told, &id, true);
        assert_eq!(titles(&told), ["New", "Old"]);

        let mut renamed_elsewhere = threads(&["Old", "Old"]);
        renames.keep(&mut renamed_elsewhere);
        assert_eq!(titles(&renamed_elsewhere), ["Old", "Old"], "the rename is over");
    }

    #[test]
    fn a_refused_title_gives_way_to_the_one_before() {
        let id = ThreadId("0".into());
        let mut renames = Renames::default();
        let mut listed = threads(&["Old"]);
        renames.start(&mut listed, &id, "New");
        renames.answered(&mut listed, &id, false);
        assert_eq!(titles(&listed), ["Old"]);

        renames.start(&mut listed, &id, "New");
        listed[0].title = "Another client's".into();
        renames.answered(&mut listed, &id, false);
        assert_eq!(titles(&listed), ["Another client's"]);
    }

    #[test]
    fn a_thread_renamed_twice_keeps_the_last_title() {
        let id = ThreadId("0".into());
        let mut renames = Renames::default();
        let mut listed = threads(&["Old"]);
        renames.start(&mut listed, &id, "First");
        renames.start(&mut listed, &id, "Second");
        let mut told = threads(&["Old"]);
        renames.keep(&mut told);
        assert_eq!(titles(&told), ["Second"]);
        renames.answered(&mut told, &id, true);
        let mut told = threads(&["First"]);
        renames.keep(&mut told);
        assert_eq!(titles(&told), ["Second"]);
    }

    #[test]
    fn only_another_title_is_a_new_one() {
        assert_eq!(new_title("Old", "  New one "), Some("New one".into()));
        assert_eq!((new_title("Old", "  "), new_title("Old", "Old ")), (None, None));
    }
}
