//! The commands the chat does itself, typed as the agent's are: `/model`.

use loft_protocol::SlashCommandInfo;

use crate::action::{Action, PopupOf};

/// What a message that is one of the chat's own commands does.
#[derive(Debug, PartialEq)]
pub enum Command {
    Does(Action),
    Rename(String),
}

const COMMANDS: [(&str, &str); 11] = [
    ("new", "Start a new thread"),
    ("threads", "Show another thread"),
    ("model", "Choose the agent and its model"),
    ("effort", "Choose how much the model thinks"),
    ("mode", "Choose what the agent may do without asking"),
    ("usage", "Show how full the context is, the plan's limits and what the thread used"),
    ("rename", "Name this thread"),
    ("fork", "Go on in a new thread that knows this one"),
    ("diff", "Show what is changed"),
    ("artifacts", "Show the artifacts, images, subagents, threads and changed files"),
    ("reconnect", "Start the agent again on the next message"),
];

/// The chat's own commands, for the list of those that can be typed.
pub fn listed() -> impl Iterator<Item = SlashCommandInfo> {
    COMMANDS.into_iter().map(|(name, description)| SlashCommandInfo { name: name.into(), description: description.into(), builtin: true, ..Default::default() })
}

/// The command `message` is, when it is one of the chat's own.
pub fn command_in(message: &str) -> Option<Command> {
    let (name, argument) = message.trim().strip_prefix('/')?.split_once(' ').unwrap_or((message.trim().strip_prefix('/')?, ""));
    let action = match (name, argument.trim()) {
        ("rename", title) if !title.is_empty() => return Some(Command::Rename(title.to_string())),
        (_, argument) if !argument.is_empty() => return None,
        ("new", _) => Action::NewThread,
        ("threads", _) => Action::Open(PopupOf::Threads),
        ("model", _) => Action::Open(PopupOf::Model),
        ("effort", _) => Action::Open(PopupOf::Effort),
        ("mode", _) => Action::Open(PopupOf::Mode),
        ("usage", _) => Action::Open(PopupOf::Usage),
        ("fork", _) => Action::Open(PopupOf::Fork(None)),
        ("diff", _) => Action::ShowChanges,
        ("artifacts", _) => Action::Open(PopupOf::Artifacts),
        ("reconnect", _) => Action::ReconnectAgent,
        _ => return None,
    };
    Some(Command::Does(action))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_whole_command_is_the_chats() {
        assert_eq!(command_in(" /model "), Some(Command::Does(Action::Open(PopupOf::Model))));
        assert_eq!(command_in("/rename Fix the build"), Some(Command::Rename("Fix the build".into())));
        assert_eq!(command_in("/model opus"), None);
        assert_eq!(command_in("/compact"), None);
        assert_eq!(command_in("a /new one"), None);
    }

    #[test]
    fn every_command_listed_does_something() {
        assert!(COMMANDS.iter().filter(|(name, _)| *name != "rename").all(|(name, _)| command_in(&format!("/{name}")).is_some()));
    }
}
