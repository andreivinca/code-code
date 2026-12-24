//! Closing a thread: what still runs of it, which its user is asked about first, and
//! closing it at its host, which ends its agent.

use agent_chat_connect::thread_workspace;
use loft_client::Client;
use loft_protocol::{Request, Thread, ThreadActivity, ThreadId, ThreadStatus};

/// What of `thread` ends when it closes, for people, one line each: what its agent does,
/// waits for or is to do.
pub fn still_running(thread: &Thread) -> Vec<String> {
    let at_work = match thread.status {
        ThreadStatus::Running => Some("Its agent, which is working".to_owned()),
        ThreadStatus::WaitingApproval => Some("Its agent, which waits for your answer".to_owned()),
        _ => None,
    };
    let resuming = thread.limit.as_ref().is_some_and(|limit| limit.resume);
    let resumes = resuming.then(|| "Its agent, which carries on when its usage limit resets".to_owned());
    let background = thread.waiting_on.iter().map(|what| format!("In the background: {what}"));
    at_work.into_iter().chain(resumes).chain(background).collect()
}

/// Close `thread` at its host, which `client` is connected to, ending its agent. While it
/// still runs something, it stays open unless `stop` says to stop that; answers what.
pub async fn close_at_host(client: &Client, thread: ThreadId, stop: bool) -> anyhow::Result<Vec<String>> {
    if !stop {
        let running = still_running(&thread_workspace(client, thread.clone()).await?);
        if !running.is_empty() {
            return Ok(running);
        }
    }
    client.request(Request::SetThreadActive { thread_id: thread, activity: ThreadActivity::Close, stop }).await?;
    Ok(Vec::new())
}

/// What the user is asked before a thread that still runs something closes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub title: String,
    /// What the list of [`Self::running`] is.
    pub detail: &'static str,
    /// What ends with the thread, one line each.
    pub running: Vec<String>,
}

impl Question {
    /// The question about the thread titled `title`, with which `running` ends.
    pub fn new(title: &str, running: Vec<String>) -> Self {
        Self { title: format!("Close “{title}”?"), detail: "Closing it also ends:", running }
    }
}

#[cfg(test)]
mod tests {
    use loft_protocol::LimitStop;

    use super::*;

    fn thread(status: ThreadStatus) -> Thread {
        let mut thread: Thread = serde_json::from_value(serde_json::json!({
            "id": "one", "project_id": "p", "title": "one", "harness": "claude", "cwd": "/src",
            "model": null, "permission_mode": null, "native_session_id": null,
            "status": "idle", "created_at_ms": 0, "updated_at_ms": 0,
        }))
        .unwrap();
        thread.status = status;
        thread
    }

    #[test]
    fn a_thread_says_what_ends_with_it() {
        let mut idle = thread(ThreadStatus::Idle);
        assert!(still_running(&idle).is_empty());
        idle.waiting_on = vec!["npm run dev".into()];
        assert_eq!(still_running(&idle), ["In the background: npm run dev"]);
        idle.status = ThreadStatus::Running;
        assert_eq!(still_running(&idle), ["Its agent, which is working", "In the background: npm run dev"]);
        assert_eq!(still_running(&thread(ThreadStatus::WaitingApproval)).len(), 1);
    }

    #[test]
    fn a_thread_stopped_by_a_limit_runs_only_when_it_is_to_carry_on() {
        let mut limited = thread(ThreadStatus::Error);
        limited.limit = Some(LimitStop { resets_at_ms: None, resume: false });
        assert!(still_running(&limited).is_empty());
        limited.limit = Some(LimitStop { resets_at_ms: None, resume: true });
        assert_eq!(still_running(&limited).len(), 1);
    }
}
