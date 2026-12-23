// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf: crates/loft-ui/src/completion.rs, what can be completed.
//! What the composer completes: `/` at the start one of the agent's commands, `@` anywhere
//! a file of the thread's workspace.

use std::ops::Range;

use loft_protocol::SlashCommandInfo;

/// What is being completed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Slash,
    File,
}

/// What the cursor is in the middle of typing, if it's completable.
pub fn trigger(text: &str, cursor: usize) -> Option<(Kind, Range<usize>, String)> {
    let cursor = cursor.min(text.len());
    let before = text.get(..cursor)?;
    let start = before
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(0);
    let token = &before[start..];
    if let Some(query) = token.strip_prefix('/')
        && start == 0
    {
        return Some((Kind::Slash, start..cursor, query.to_owned()));
    }
    if let Some(query) = token.strip_prefix('@') {
        return Some((Kind::File, start..cursor, query.to_owned()));
    }
    None
}

/// Slash commands matching `query`: name prefix matches first, then other
/// name matches, then description matches; the agent's order within each.
pub fn match_commands(commands: &[SlashCommandInfo], query: &str) -> Vec<SlashCommandInfo> {
    let q = query.to_lowercase();
    let mut ranked: Vec<(u8, usize, &SlashCommandInfo)> = Vec::new();
    for (ix, c) in commands.iter().enumerate() {
        let name = c.name.to_lowercase();
        let rank = if name.starts_with(&q) {
            0
        } else if name.contains(&q) {
            1
        } else if !q.is_empty() && c.description.to_lowercase().contains(&q) {
            2
        } else {
            continue;
        };
        ranked.push((rank, ix, c));
    }
    ranked.sort_by_key(|(rank, ix, _)| (*rank, *ix));
    ranked.into_iter().map(|(.., c)| c.clone()).collect()
}

/// Commands as names only (agents that don't describe them).
pub fn bare_commands(names: &[String]) -> Vec<SlashCommandInfo> {
    names
        .iter()
        .map(|name| SlashCommandInfo {
            name: name.clone(),
            ..Default::default()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triggers() {
        assert_eq!(trigger("/com", 4).map(|t| t.2), Some("com".into()));
        assert!(trigger("say /com", 8).is_none(), "slash only at the start");
        let (kind, range, q) = trigger("look at @src/ma please", 15).unwrap();
        assert_eq!((kind, range, q.as_str()), (Kind::File, 8..15, "src/ma"));
        assert!(trigger("plain words", 11).is_none());
        assert_eq!(
            trigger("日本 @x", "日本 @x".len()).map(|t| t.2),
            Some("x".into())
        );
    }

    #[test]
    fn commands_prefix_first() {
        let mut cmds =
            bare_commands(&["review", "compact", "context", "pr-comments"].map(String::from));
        cmds[0].description = "Look it over".into();
        let names = |q: &str| -> Vec<String> {
            match_commands(&cmds, q)
                .into_iter()
                .map(|c| c.name)
                .collect()
        };
        assert_eq!(names("co"), vec!["compact", "context", "pr-comments"]);
        // Every command shows for "/", in the agent's order.
        assert_eq!(
            names(""),
            vec!["review", "compact", "context", "pr-comments"]
        );
        // Descriptions match too, after names.
        assert_eq!(names("over"), vec!["review"]);
    }
}
