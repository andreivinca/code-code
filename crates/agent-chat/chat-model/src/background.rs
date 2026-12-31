//! What a thread's agent left running in the background, as the chats tell of it.

use loft_protocol::{BackgroundTask, Thread};

use crate::active::is_working;

/// The background tasks listed as such: subagents have a list of their own.
pub fn listed(thread: &Thread) -> impl Iterator<Item = &BackgroundTask> {
    thread.background_tasks.iter().filter(|task| !task.subagent)
}

/// What a resting thread says of the work its agent left running.
#[derive(Debug, PartialEq, Eq)]
pub struct LeftRunning {
    /// Whether the agent goes on once the work ends.
    pub awaited: bool,
    pub what: String,
}

impl LeftRunning {
    /// `None` while the agent of `thread` works, or when it left nothing running.
    pub fn of(thread: &Thread) -> Option<Self> {
        if is_working(thread.status) {
            return None;
        }
        let awaited = thread.is_waiting();
        let titles = match awaited {
            true => thread.waiting_on.iter().map(String::as_str).collect(),
            false => thread.in_background(),
        };
        let what = match titles.as_slice() {
            [] => return None,
            [title] => title_line(title),
            titles => format!("{} background tasks", titles.len()),
        };
        Some(Self { awaited, what })
    }

    /// What comes before [`Self::what`].
    pub fn verb(&self) -> &'static str {
        match self.awaited {
            true => "Waiting on",
            false => "Still running",
        }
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
        LeftRunning::of(thread).map(|left| format!("{} {}", left.verb(), left.what))
    }

    #[test]
    fn a_resting_thread_says_whether_its_agent_waits_for_what_runs() {
        assert_eq!(says(&resting(&[], &[])), None);
        assert_eq!(says(&resting(&["build"], &["build"])).unwrap(), "Waiting on build");
        assert_eq!(says(&resting(&["build", "test"], &[])).unwrap(), "Waiting on 2 background tasks", "a host that tells no more");
        assert_eq!(says(&resting(&[], &["npm run dev"])).unwrap(), "Still running npm run dev");
        let working = Thread { status: ThreadStatus::Running, ..resting(&["build"], &["build"]) };
        assert_eq!(says(&working), None);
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
