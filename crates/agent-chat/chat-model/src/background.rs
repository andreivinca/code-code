//! What a thread's agent left running in the background, and the threads it waits for, as the
//! chats tell of it.

use loft_protocol::{BackgroundTask, Thread};

use crate::active::is_working;

/// The background tasks listed as such: subagents have a list of their own.
pub fn listed(thread: &Thread) -> impl Iterator<Item = &BackgroundTask> {
    thread.background_tasks.iter().filter(|task| !task.subagent)
}

/// What a resting thread says of the work its agent left running, or sent to other threads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeftRunning {
    /// Whether the agent goes on by itself once the work ends.
    pub awaited: bool,
    pub what: String,
}

impl LeftRunning {
    /// `None` while the agent of `thread` works, or when it left nothing running.
    pub fn of(thread: &Thread) -> Option<Self> {
        if is_working(thread.status) {
            return None;
        }
        let awaited = thread.goes_on();
        let (tasks, threads) = match awaited {
            true => (thread.waiting_on.iter().map(String::as_str).collect(), thread.waits_for_threads.as_slice()),
            false => (thread.in_background(), Default::default()),
        };
        let tasks = match tasks.as_slice() {
            [] => Vec::new(),
            [title] => vec![title_line(title)],
            titles => counted(titles.len(), thread),
        };
        let threads = match threads {
            [] => None,
            [title] if title.is_empty() => Some("another thread".to_owned()),
            [title] => Some(format!("the thread {title}")),
            titles => Some(format!("{} threads", titles.len())),
        };
        let what: Vec<String> = tasks.into_iter().chain(threads).collect();
        (!what.is_empty()).then(|| Self { awaited, what: enumerated(&what) })
    }

    /// What comes before [`Self::what`].
    pub fn verb(&self) -> &'static str {
        match self.awaited {
            true => "Waiting on",
            false => "Still running",
        }
    }

    /// It in one line.
    pub fn line(&self) -> String {
        format!("{} {}", self.verb(), self.what)
    }
}

/// How many of the `count` things `thread` left running are background tasks, and how many
/// are subagents. An agent always waits for its subagents, so they are among those it waits
/// for too.
fn counted(count: usize, thread: &Thread) -> Vec<String> {
    let subagents = thread.background_tasks.iter().filter(|task| task.subagent).count();
    let kinds = [(count.saturating_sub(subagents), "background task"), (subagents, "subagent")];
    kinds.into_iter().filter(|(count, _)| *count > 0).map(|(count, kind)| format!("{count} {kind}{}", if count == 1 { "" } else { "s" })).collect()
}

/// `parts` as a sentence lists them: "a, b and c".
fn enumerated(parts: &[String]) -> String {
    match parts {
        [first @ .., before, last] if !first.is_empty() => format!("{}, {before} and {last}", first.join(", ")),
        parts => parts.join(" and "),
    }
}

/// The `title` of a background task in one line. A command without a
/// description is named by its text, which can be a whole script.
pub fn title_line(title: &str) -> String {
    let mut lines = title.lines().map(str::trim).filter(|line| !line.is_empty());
    match (lines.next(), lines.next()) {
        (Some(line), Some(_)) => format!("{line} …"),
        (Some(line), None) => line.to_owned(),
        (None, _) => "a background task".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use loft_protocol::ThreadStatus;

    use super::*;

    fn task(title: &str) -> BackgroundTask {
        BackgroundTask { id: title.into(), title: title.into(), started_at_ms: 0, item_id: None, subagent: false, stoppable: true }
    }

    fn resting(waiting_on: &[&str], tasks: &[&str]) -> Thread {
        let thread = serde_json::json!({
            "id": "one", "project_id": "p", "title": "t", "harness": "codex", "cwd": "/", "status": "idle",
            "created_at_ms": 0, "updated_at_ms": 0, "waiting_on": waiting_on, "workspace": { "kind": "local" },
        });
        Thread { background_tasks: tasks.iter().map(|title| task(title)).collect(), ..serde_json::from_value(thread).unwrap() }
    }

    fn says(thread: &Thread) -> Option<String> {
        LeftRunning::of(thread).map(|left| left.line())
    }

    #[test]
    fn a_resting_thread_says_whether_its_agent_waits_for_what_runs() {
        assert_eq!(says(&resting(&[], &[])), None);
        assert_eq!(says(&resting(&["build"], &["build"])).unwrap(), "Waiting on build");
        assert_eq!(says(&resting(&["build", "test"], &[])).unwrap(), "Waiting on 2 background tasks", "a host that tells no more");
        assert_eq!(says(&resting(&[], &["npm run dev"])).unwrap(), "Still running npm run dev");
        let sent_work = |titles: &[&str], tasks: &[&str]| Thread { waits_for_threads: titles.iter().map(|title| (*title).into()).collect(), ..resting(tasks, &["npm run dev"]) };
        assert_eq!(says(&sent_work(&["Fix the login"], &[])).unwrap(), "Waiting on the thread Fix the login", "not on the server it left running");
        assert_eq!(says(&sent_work(&["a", "b"], &["build"])).unwrap(), "Waiting on build and 2 threads");
        assert_eq!(says(&sent_work(&[""], &[])).unwrap(), "Waiting on another thread");
        let working = Thread { status: ThreadStatus::Running, ..resting(&["build"], &["build"]) };
        assert_eq!(says(&working), None);
    }

    #[test]
    fn subagents_are_counted_apart_from_the_background_tasks() {
        let left = |tasks: &[&str], subagents: &[&str]| {
            let titles: Vec<&str> = tasks.iter().chain(subagents).copied().collect();
            let mut thread = resting(&titles, &titles);
            for subagent in &mut thread.background_tasks[tasks.len()..] {
                subagent.subagent = true;
            }
            thread
        };
        assert_eq!(says(&left(&["build", "test"], &["Review"])).unwrap(), "Waiting on 2 background tasks and 1 subagent");
        assert_eq!(says(&left(&["build"], &["Review"])).unwrap(), "Waiting on 1 background task and 1 subagent");
        assert_eq!(says(&left(&[], &["Review", "Docs"])).unwrap(), "Waiting on 2 subagents");
        assert_eq!(says(&left(&[], &["Review"])).unwrap(), "Waiting on Review");
        let sent_work = Thread { waits_for_threads: vec!["a".into(), "b".into()], ..left(&["build", "test"], &["Review"]) };
        assert_eq!(says(&sent_work).unwrap(), "Waiting on 2 background tasks, 1 subagent and 2 threads");
    }

    #[test]
    fn a_task_named_by_a_whole_script_shows_its_first_line() {
        assert_eq!(title_line("sleep 30"), "sleep 30");
        assert_eq!(title_line("\ncat > a.py <<'E'\r\nx = 1\r\nE"), "cat > a.py <<'E' …");
        assert_eq!(title_line(" \n"), "a background task");
    }

    #[test]
    fn a_subagent_is_not_listed_among_the_background_tasks() {
        let mut thread = resting(&[], &["npm run dev", "Review"]);
        thread.background_tasks[1].subagent = true;
        assert_eq!(listed(&thread).map(|task| task.title.as_str()).collect::<Vec<_>>(), ["npm run dev"]);
    }
}
