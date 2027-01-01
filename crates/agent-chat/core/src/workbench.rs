// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf: crates/loft-core/src/workbench.rs, and changed: only finding files (`FindFiles`), what the composer's `@` needs, and the agent-facing thread queries (`ListThreads`, `ThreadOutcome`, `ReadThread`), without agents' read limits; a thread's outcome also has its open approvals and questions, its queue, and its last turn's id; listed threads and outcomes say where the thread works, a list can keep to one IDE project's threads, a thread whose worktree is not made yet has no files, and a thread's outcome has what its agent reported and the thread that started it, whose own are listed (`ListSpawnedThreads`); a listed thread for the side questions of another says whose.
//! Workbench services on the core: scoped file access, diffs from
//! checkpoints, and agent-facing thread queries (ADR-0013).

use crate::{Core, CoreResult, project_threads};
use loft_protocol::{
    ErrorBody, ErrorCode, FsRoot, ItemBody, ItemStatus, ProjectId, ReadDetail, ThreadId, Turn,
    TurnStatus,
};
use std::path::{Path, PathBuf};

const MAX_INDEXED_FILES: usize = 100_000;

/// All files under `dir`, relative, honoring .gitignore (skips `.git`).
pub(crate) fn walk_files(dir: &Path) -> Vec<String> {
    let walker = ignore::WalkBuilder::new(dir)
        .hidden(false)
        .git_ignore(true)
        .git_exclude(true)
        .parents(true)
        .filter_entry(|e| e.file_name() != ".git")
        .build();
    walker
        .flatten()
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
        .filter_map(|e| {
            e.path()
                .strip_prefix(dir)
                .ok()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
        })
        .take(MAX_INDEXED_FILES)
        .collect()
}

/// Fuzzy-rank `files` against `query` (subsequence match; bonuses for
/// matches in the file name, at segment starts, and in runs). An empty
/// query lists the shortest paths first.
pub(crate) fn fuzzy_find(files: &[String], query: &str, limit: usize) -> Vec<String> {
    let q: Vec<char> = query
        .to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let mut scored: Vec<(i64, &String)> = files
        .iter()
        .filter_map(|f| score(f, &q).map(|s| (s, f)))
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.len().cmp(&b.1.len())));
    scored
        .into_iter()
        .take(limit)
        .map(|(_, f)| f.clone())
        .collect()
}

fn score(path: &str, q: &[char]) -> Option<i64> {
    if q.is_empty() {
        return Some(-(path.len() as i64));
    }
    let lower: Vec<char> = path.to_lowercase().chars().collect();
    let name_start = path
        .rfind('/')
        .map(|i| path[..=i].chars().count())
        .unwrap_or(0);
    let mut score = 0i64;
    let mut qi = 0;
    let mut prev: Option<usize> = None;
    for (i, c) in lower.iter().enumerate() {
        if qi < q.len() && *c == q[qi] {
            score += 1;
            if i >= name_start {
                score += 3;
            }
            if i == 0 || matches!(lower[i - 1], '/' | '_' | '-' | '.') {
                score += 4;
            }
            if prev == Some(i.wrapping_sub(1)) {
                score += 5;
            }
            prev = Some(i);
            qi += 1;
        }
    }
    (qi == q.len()).then_some(score - (path.len() as i64) / 8)
}

impl Core {
    /// Absolute directory for a root.
    pub fn root_dir(&self, root: &FsRoot) -> CoreResult<PathBuf> {
        let path = match root {
            FsRoot::Project(id) => {
                self.with_store(|s| s.project(id))?
                    .ok_or_else(|| ErrorBody::new(ErrorCode::NotFound, "project not found"))?
                    .root_path
            }
            FsRoot::Thread(id) => {
                let thread = self
                    .with_store(|s| s.thread(id))?
                    .ok_or_else(|| ErrorBody::new(ErrorCode::NotFound, "thread not found"))?;
                // Its worktree was cleaned up (the next message makes a new
                // one): until then its files, terminal and turn diffs are
                // the project's.
                let released = matches!(
                    thread.workspace,
                    loft_protocol::ThreadWorkspace::Released { .. }
                ) && !Path::new(&thread.cwd).exists();
                if released {
                    return self.root_dir(&FsRoot::Project(thread.project_id));
                }
                if matches!(
                    thread.workspace,
                    loft_protocol::ThreadWorkspace::NewWorktree { .. }
                ) {
                    return Err(ErrorBody::new(
                        ErrorCode::Conflict,
                        "the thread's worktree is made when its first message is sent",
                    ));
                }
                thread.cwd
            }
        };
        Ok(PathBuf::from(path))
    }

    /// The threads, at most 200: of `project` only, and of those only the
    /// IDE project `owner`'s, when given.
    pub(crate) fn list_threads_json(
        &self,
        query: Option<&str>,
        project: Option<&ProjectId>,
        include: impl Fn(&loft_protocol::Thread) -> bool,
    ) -> CoreResult<serde_json::Value> {
        let (threads, projects) = self.with_store(|s| Ok((s.threads()?, s.projects()?)))?;
        let q = query.map(str::to_lowercase);
        let rows: Vec<serde_json::Value> = threads
            .iter()
            .filter(|t| project.is_none_or(|p| &t.project_id == p))
            .filter(|t| include(t))
            .filter(|t| {
                q.as_ref()
                    .is_none_or(|q| t.title.to_lowercase().contains(q))
            })
            .take(200)
            .map(|t| {
                let project = projects
                    .iter()
                    .find(|p| p.id == t.project_id)
                    .map(|p| p.name.clone())
                    .unwrap_or_default();
                serde_json::json!({
                    "thread_id": t.id, "title": t.title, "project": project,
                    "harness": t.harness, "status": t.status, "updated_at_ms": t.updated_at_ms,
                    "workspace": project_threads::workspace_json(t),
                    "active": t.shared_activity(loft_store::now_ms()),
                    "waiting_on": t.waiting_on,
                    "waits_for_threads": t.waits_for_threads,
                    "spawned_by": spawned_by(t),
                    "aside_of": t.aside_of(),
                    "tests_of": t.tests_of(),
                })
            })
            .collect();
        Ok(serde_json::Value::Array(rows))
    }

    /// Where a thread stands, for the agent orchestrating it.
    pub(crate) fn thread_outcome(&self, id: &ThreadId) -> CoreResult<serde_json::Value> {
        // Asked once a second for every thread an agent is waiting on, so
        // the items are not read whole: only back to the latest answer.
        let (thread, turns, reply, last_activity, requests, queue) = self.with_store(|s| {
            // The latest answer: the last top-level agent message.
            let reply = s.find_item_newest_first(id, |i| match i.body {
                ItemBody::AssistantMessage { text }
                    if i.parent_id.is_none() && !text.trim().is_empty() =>
                {
                    Some(text)
                }
                _ => None,
            })?;
            Ok((
                s.thread(id)?,
                s.turns(id)?,
                reply,
                s.last_item_update_ms(id)?,
                s.requests(id)?,
                s.queue(id)?,
            ))
        })?;
        let thread =
            thread.ok_or_else(|| ErrorBody::new(ErrorCode::NotFound, "thread not found"))?;
        const MAX: usize = 20_000;
        let reply = reply.map(|t| {
            if t.len() > MAX {
                let mut end = MAX;
                while !t.is_char_boundary(end) {
                    end -= 1;
                }
                format!("{}\n[truncated]", &t[..end])
            } else {
                t
            }
        });
        let last = turns.last();
        let now = loft_store::now_ms();
        let costs: Vec<f64> = turns
            .iter()
            .filter_map(|t| t.usage.as_ref()?.cost_usd)
            .collect();
        let total_cost = (!costs.is_empty()).then(|| round2(costs.iter().sum()));
        Ok(serde_json::json!({
            "thread_id": thread.id,
            "title": thread.title,
            "project_id": thread.project_id,
            "status": standing(&thread),
            "agent": thread.harness,
            "model": thread.model,
            "effort": thread.effort,
            "permission_mode": thread.permission_mode,
            "cwd": thread.cwd,
            "workspace": project_threads::workspace_json(&thread),
            "turns": turns.len(),
            "last_turn": last.map(|t| turn_stats(t, now)),
            "total_cost_usd": total_cost,
            "last_activity_s_ago": last_activity.map(|at| secs(now - at)),
            "result": last.and_then(|t| t.result.as_ref()),
            "limit": thread.limit,
            "spawned_by": spawned_by(&thread),
            "waiting_on": thread.waiting_on,
            "waits_for_threads": thread.waits_for_threads,
            "background_tasks": background_tasks(&thread, now),
            "open_requests": requests
                .iter()
                .filter(|r| r.status == loft_protocol::RequestStatus::Open)
                .map(|r| serde_json::json!({
                    "request_id": r.id,
                    "kind": r.kind,
                    "title": r.title,
                    "detail": r.detail,
                    "options": r.options,
                }))
                .collect::<Vec<_>>(),
            "queued": queue
                .iter()
                .map(|q| serde_json::json!({
                    "id": q.id,
                    "text": q.text,
                    "attachments": q.attachments.iter().map(|a| &a.name).collect::<Vec<_>>(),
                }))
                .collect::<Vec<_>>(),
            "latest_reply": reply,
        }))
    }

    /// The threads started from `id` here, by its agent or for the user's side questions
    /// about it (`aside`), the one that changed last first, each with those started from it
    /// (`spawned`). Only a thread with no message yet is given the one that started it, so
    /// none is under itself.
    pub(crate) fn spawned_threads(&self, id: &ThreadId) -> CoreResult<serde_json::Value> {
        let threads = self.with_store(|s| s.threads())?;
        Ok(spawned_of(&threads, id))
    }

    /// A readable transcript of a thread for another agent.
    pub(crate) fn read_thread_text(&self, id: &ThreadId, detail: ReadDetail) -> CoreResult<String> {
        let (thread, items) = self.with_store(|s| Ok((s.thread(id)?, s.items(id)?)))?;
        let thread =
            thread.ok_or_else(|| ErrorBody::new(ErrorCode::NotFound, "thread not found"))?;
        let turns = self.with_store(|s| s.turns(id))?;
        let now = loft_store::now_ms();
        let mut out = format!(
            "# {}\nthread_id: {} · harness: {} · cwd: {} · times are UTC, now {}\n\n",
            thread.title,
            thread.id,
            thread.harness,
            thread.cwd,
            utc(now)
        );
        let mut in_turn = None;
        for item in items.iter().filter(|i| i.parent_id.is_none()) {
            if let Some(turn) = item
                .turn_id
                .as_ref()
                .filter(|t| in_turn != Some(*t))
                .and_then(|t| turns.iter().find(|turn| &turn.id == t))
            {
                in_turn = Some(&turn.id);
                out.push_str(&turn_heading(turn, now));
            }
            let at = clock(item.started_at_ms.unwrap_or(item.updated_at_ms));
            match &item.body {
                ItemBody::ContextSummary { text } => {
                    out.push_str(&format!("## Inherited context · {at}\n{text}\n\n"))
                }
                ItemBody::Handoff {
                    from_harness,
                    to_harness,
                    selected_items,
                    omitted_items,
                    ..
                } => out.push_str(&format!(
                    "## Context handoff ({from_harness} -> {to_harness}; {selected_items} selected, {omitted_items} omitted) · {at}\n\n"
                )),
                ItemBody::UserMessage { text, .. } => {
                    out.push_str(&format!("## User · {at}\n{text}\n\n"))
                }
                ItemBody::AssistantMessage { text } if !text.trim().is_empty() => {
                    out.push_str(&format!("## Assistant · {at}\n{text}\n\n"))
                }
                ItemBody::ToolCall {
                    tool,
                    title,
                    output,
                    ..
                } if detail == ReadDetail::Full => {
                    let took = match (item.status, item.started_at_ms) {
                        (ItemStatus::InProgress, Some(start)) => {
                            format!("running {}", span(now - start))
                        }
                        (_, Some(start)) => span(item.updated_at_ms - start),
                        (_, None) => String::new(),
                    };
                    out.push_str(&format!("- tool `{tool}` · {at} · {took}: {title}\n"));
                    if let Some(o) = output.as_ref().filter(|o| !o.trim().is_empty()) {
                        let short: String = o.chars().take(600).collect();
                        out.push_str(&format!("  output: {}\n", short.replace('\n', "\n  ")));
                    }
                }
                ItemBody::Error { text } => out.push_str(&format!("> error: {text}\n\n")),
                _ => {}
            }
        }
        const MAX: usize = 60_000;
        if out.len() > MAX {
            let mut cut = out.len() - MAX;
            while !out.is_char_boundary(cut) {
                cut += 1;
            }
            out = format!("[… {cut} earlier characters omitted …]\n{}", &out[cut..]);
        }
        Ok(out)
    }
}

/// What `thread`'s agent left running in the background, as the agents following it read it.
fn background_tasks(thread: &loft_protocol::Thread, now: i64) -> Vec<serde_json::Value> {
    let tasks = thread.background_tasks.iter();
    tasks
        .map(|task| {
            serde_json::json!({
                "task_id": task.id,
                "title": task.title,
                "subagent": task.subagent,
                "can_stop": task.stoppable,
                "running_s": secs(now - task.started_at_ms),
            })
        })
        .collect()
}

/// Whether `thread`'s agent works, and what it waits for, as the agents following it read it.
fn standing(thread: &loft_protocol::Thread) -> &'static str {
    match thread.status {
        _ if thread.is_waiting() => "waiting_on_background_work",
        loft_protocol::ThreadStatus::Running => "running",
        loft_protocol::ThreadStatus::WaitingApproval => "waiting_for_approval",
        loft_protocol::ThreadStatus::Error => "error",
        loft_protocol::ThreadStatus::Archived => "archived",
        _ => "idle",
    }
}

/// The threads among `threads` started from `id`, with those started from them.
fn spawned_of(threads: &[loft_protocol::Thread], id: &ThreadId) -> serde_json::Value {
    threads
        .iter()
        .filter(|thread| started_from(thread) == Some(id))
        .map(|thread| {
            serde_json::json!({
                "thread_id": thread.id,
                "title": thread.title,
                "status": standing(thread),
                "aside": thread.aside_of().is_some(),
                "tests": thread.tests.is_some(),
                "project_path": thread.ide_binding.as_ref().map(|binding| &binding.project_path),
                "spawned": spawned_of(threads, &thread.id),
            })
        })
        .collect()
}

/// The thread `thread` is under: the one whose agent started it, or whose side questions
/// or test runs it is for.
pub(crate) fn started_from(thread: &loft_protocol::Thread) -> Option<&ThreadId> {
    spawned_by(thread).or(thread.aside_of()).or(thread.tests_of())
}

/// The thread whose agent started `thread`, if one did.
fn spawned_by(thread: &loft_protocol::Thread) -> Option<&ThreadId> {
    let parent = thread.parent.as_ref()?;
    (parent.kind == loft_protocol::ForkKind::Spawned).then_some(&parent.thread_id)
}

/// A turn's timing, tokens, cost and context, for `thread_status`.
fn turn_stats(t: &Turn, now: i64) -> serde_json::Value {
    let end = t.ended_at_ms.unwrap_or(now);
    let u = t.usage.as_ref();
    serde_json::json!({
        "turn_id": t.id,
        "status": t.status,
        "model": t.model,
        "effort": t.effort,
        "error": t.error,
        "started_at": utc(t.started_at_ms),
        "ended_at": t.ended_at_ms.map(utc),
        "duration_s": secs(end - t.started_at_ms),
        "tokens": u.map(|u| serde_json::json!({
            "input": u.input_tokens,
            "output": u.output_tokens,
            "cache_read": u.cache_read_tokens,
            "cache_write": u.cache_write_tokens,
        })),
        "cost_usd": u.and_then(|u| u.cost_usd).map(round2),
        "context": t.context.map(|c| serde_json::json!({
            "tokens": c.tokens,
            "window": c.window,
            "percent_full": c.window.filter(|w| *w > 0)
                .map(|w| (c.tokens as f64 * 1000.0 / w as f64).round() / 10.0),
        })),
    })
}

/// `### Turn 2 · 05:16:04 → 06:17:37 (61.5 min) · 95.3M tokens · $44.49 · context 962k of 1M`
fn turn_heading(t: &Turn, now: i64) -> String {
    let mut line = format!("### Turn {} · {}", t.ordinal, clock(t.started_at_ms));
    match t.ended_at_ms {
        Some(end) => line.push_str(&format!(
            " → {} ({})",
            clock(end),
            span(end - t.started_at_ms)
        )),
        None => line.push_str(&format!(" · running for {}", span(now - t.started_at_ms))),
    }
    if t.status != TurnStatus::Running && t.status != TurnStatus::Completed {
        line.push_str(&format!(" · {:?}", t.status).to_lowercase());
    }
    if let Some(u) = &t.usage {
        let all = u.input_tokens + u.output_tokens + u.cache_read_tokens + u.cache_write_tokens;
        if all > 0 {
            line.push_str(&format!(" · {} tokens", count(all)));
        }
        if let Some(cost) = u.cost_usd {
            line.push_str(&format!(" · ${cost:.2}"));
        }
    }
    if let Some(c) = t.context {
        line.push_str(&format!(" · context {}", count(c.tokens)));
        if let Some(w) = c.window {
            line.push_str(&format!(" of {}", count(w)));
        }
    }
    line.push_str("\n\n");
    line
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn secs(ms: i64) -> f64 {
    (ms.max(0) as f64 / 100.0).round() / 10.0
}

/// `0.4s`, `12s`, `3.5 min`, `1.2 h`.
fn span(ms: i64) -> String {
    let s = ms.max(0) as f64 / 1000.0;
    if s < 10.0 {
        format!("{s:.1}s")
    } else if s < 120.0 {
        format!("{s:.0}s")
    } else if s < 7200.0 {
        format!("{:.1} min", s / 60.0)
    } else {
        format!("{:.1} h", s / 3600.0)
    }
}

/// `950`, `28k`, `962k`, `1M`, `95.3M`.
fn count(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..999_500 => format!("{}k", (n as f64 / 1e3).round()),
        _ => {
            let m = format!("{:.1}", n as f64 / 1e6);
            format!("{}M", m.trim_end_matches(".0"))
        }
    }
}

/// `2026-11-11T06:17:37Z`
pub(crate) fn utc(ms: i64) -> String {
    let (days, secs) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000) / 1000);
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

/// `06:17:37` (UTC)
fn clock(ms: i64) -> String {
    utc(ms)[11..19].to_owned()
}

#[cfg(test)]
mod find_tests {
    use super::fuzzy_find;

    #[test]
    fn fuzzy_ranks_file_names_first() {
        let files: Vec<String> = [
            "src/main.rs",
            "src/workspace/mod.rs",
            "docs/maintenance.md",
            "crates/loft-ui/src/workspace.rs",
            "README.md",
        ]
        .map(String::from)
        .into();
        let hits = fuzzy_find(&files, "workspace", 3);
        assert_eq!(hits.len(), 2);
        assert!(hits.iter().all(|h| h.contains("workspace")), "{hits:?}");
        assert_eq!(fuzzy_find(&files, "main", 1), vec!["src/main.rs"]);
        assert_eq!(fuzzy_find(&files, "rdme", 1), vec!["README.md"]);
        assert!(fuzzy_find(&files, "zzz", 5).is_empty());
        assert_eq!(
            fuzzy_find(&files, "", 1),
            vec!["README.md"],
            "shortest first"
        );
    }
}
