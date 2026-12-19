//! The user's suggestions for coding agents on how to use code-code's MCP server: a
//! Markdown file the user writes, `agent-instructions.md` in code-code's folder of the
//! user's config. It is written with [`DEFAULT`], which says nothing to agents, the first
//! time it is opened; agents get what the user wrote there, as it is.
//!
//! code-code used to start the file with suggestions of its own ([`RETIRED`]), which told
//! every agent to hand its work to another. A file still holding just those is left as it
//! is on disk, and agents no longer get it: what an agent hears of its part now depends on
//! who it is, and the MCP server says it.

use std::path::PathBuf;

use anyhow::{Context as _, anyhow};

use crate::paths;

/// What code-code starts the file with: nothing for agents yet.
pub const DEFAULT: &str = "\
# Suggestions for coding agents

Write here what every coding agent that connects to code-code should hear. code-code sends it to them,
after what it says of its tools; while the file holds only this text, it sends nothing.
";

/// What code-code started the file with before, which agents no longer get.
pub const RETIRED: &str = "\
# Suggestions for coding agents

These are suggestions, not rules: every tool stays available, and you may use any of them.

## Let a project agent do the project's work

You can read, search and change any project's code yourself, through these tools or your own
(shell, file reads), but we recommend you don't. For work on a project, hand it to an agent that
runs inside that project, in the project's chat (not in a terminal). When a check grows into an
investigation (reading more than a few files of a project, comparing versions, changing code),
stop and hand it over:

1. Start the project agent in a new thread of that project's chat: `send_chat_message` with
   `project` set to it, `new_thread: true`, `agent` (`claude` by default, or `codex`) and the task
   as `text`; `model`, `effort` and `permission_mode` choose what it runs with
   (`list_chat_models` lists them). Give it the whole context it needs, because it knows only
   what you tell it. Keep the `thread_id` it returns.
2. Show it to the user: `show_chat` with the same `project` and `thread` set to that `thread_id`,
   so the project's Chat panel opens at the thread.
3. Follow its work with `get_chat_thread` with `wait: true` (add `transcript: \"summary\"` to read
   what it did); wait again while its `status` is still `running`. When it waits for an approval
   or an answer (`open_requests`), answer it with `answer_chat_request` only when the user asked
   for that work or would clearly agree; otherwise tell the user what it asks, who can answer it
   in the Chat panel.
4. For follow-ups on the same project, send them to its thread (`send_chat_message` with that
   `thread`) instead of starting another agent; `stop_chat` stops it.

This way the user sees each project's work in that project's own chat and can step in, and each
agent works with the project's files and tools at hand.

## Your part

- Decide which project the work belongs to: `list_projects`, and `get_editor_context` for what the
  user has in front of them (\"this\" and \"here\" usually mean the active file, caret or selection).
- Split work that spans several projects into one task per project, each for its own project agent.
- For a comparison across projects, have each project's agent gather its facts, then compare them
  yourself.
- Check the outcome: `build`, and `start` with `wait` to see that the apps run, then report to the user.
";

/// Where the file is; `None` where the system has no config folder.
pub fn path() -> Option<PathBuf> {
    paths::config_dir().map(|dir| dir.join("agent-instructions.md"))
}

/// What the file holds, as agents get it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Suggestions {
    /// Nothing: there is no file, or it holds [`DEFAULT`] only.
    None,
    /// [`RETIRED`] only, which agents no longer get.
    Retired,
    /// What the user wrote.
    Text(String),
}

/// What the file holds, as agents get it.
pub fn suggestions() -> Suggestions {
    match path().and_then(|path| std::fs::read_to_string(path).ok()) {
        Some(text) => of(text),
        None => Suggestions::None,
    }
}

/// What a file holding `text` gives agents.
fn of(text: String) -> Suggestions {
    if text == RETIRED {
        return Suggestions::Retired;
    }
    if text == DEFAULT || text.trim().is_empty() {
        return Suggestions::None;
    }
    Suggestions::Text(text)
}

/// The user's suggestions, as agents get them; empty when there are none.
pub fn read() -> String {
    match suggestions() {
        Suggestions::Text(text) => text,
        Suggestions::None | Suggestions::Retired => String::new(),
    }
}

/// The file's path, writing [`DEFAULT`] there first when there is no file yet.
pub fn ensure() -> anyhow::Result<PathBuf> {
    let path = path().ok_or_else(|| anyhow!("This system has no folder for code-code's settings"))?;
    if !path.exists() {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("Could not create {}", dir.display()))?;
        }
        std::fs::write(&path, DEFAULT).with_context(|| format!("Could not write {}", path.display()))?;
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT, RETIRED, Suggestions, of};

    #[test]
    fn agents_get_only_what_the_user_wrote() {
        assert_eq!(of(DEFAULT.to_string()), Suggestions::None);
        assert_eq!(of(RETIRED.to_string()), Suggestions::Retired);
        assert_eq!(of(format!("{RETIRED}\nAlso run the tests.\n")), Suggestions::Text(format!("{RETIRED}\nAlso run the tests.\n")));
        assert_eq!(of(" \n".to_string()), Suggestions::None);
        assert!(RETIRED.starts_with("# Suggestions for coding agents\n\nThese are suggestions, not rules"));
        assert!(RETIRED.ends_with("then report to the user.\n"));
    }
}
