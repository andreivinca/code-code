//! The suggestions code-code gives coding agents on how to use its MCP server: a
//! Markdown file the user can change, `agent-instructions.md` in code-code's folder
//! of the user's config. It is written with [`DEFAULT`] the first time it is opened;
//! until then agents get [`DEFAULT`].

use std::path::PathBuf;

use anyhow::{Context as _, anyhow};

use crate::paths;

/// The suggestions code-code starts the file with.
pub const DEFAULT: &str = "\
# Suggestions for coding agents

These are suggestions, not rules: every tool stays available, and you may use any of them.

## Let a project agent do the project's work

You can read, search and change any project's code yourself through these tools, but we recommend
you don't. For work on a project, hand it to an agent that runs inside that project:

1. Open a terminal in that project's terminal panel and start a CLI coding agent in it:
   `open_terminal` with `project` set to it, a `title` that says what it is for (for example
   \"agent: fix login\") and `command` set to the agent (for example `claude` or `codex`).
2. Tell that project agent what to do: investigate, check, change the code. Send the task with
   `send_terminal_input` and `press_enter: true`. Give it the whole context it needs, because it
   knows only what you tell it.
3. Follow its work with `get_terminal_output`, and answer its questions in the same terminal.
   Use `wait_for_events` instead of polling while it works.
4. For follow-ups on the same project, reuse its terminal (keep the `id` that `open_terminal`
   returned) instead of starting another agent.

This way the user sees each project's work in that project's own terminal and can step in, and
each agent works with the project's files and tools at hand.

## Your part

- Decide which project the work belongs to: `list_projects`, and `get_editor_context` for what the
  user has in front of them (\"this\" and \"here\" usually mean the active file, caret or selection).
- Split work that spans several projects into one task per project, each for its own project agent.
- Check the outcome: `build`, and `start` with `wait` to see that the apps run, then report to the user.
";

/// Where the file is; `None` where the system has no config folder.
pub fn path() -> Option<PathBuf> {
    paths::config_dir().map(|dir| dir.join("agent-instructions.md"))
}

/// The suggestions: the file's text, else [`DEFAULT`] while there is no file.
pub fn read() -> String {
    path().and_then(|path| std::fs::read_to_string(path).ok()).unwrap_or_else(|| DEFAULT.to_string())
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
