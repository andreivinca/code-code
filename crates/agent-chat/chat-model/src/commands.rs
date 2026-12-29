//! The commands the chat does itself, typed as the agent's are: `/model`. Every chat has the
//! same ones, whatever draws it: each does all of [`Command`].

use loft_protocol::SlashCommandInfo;

use crate::asides;

/// What a message that is one of the chat's own commands asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    NewThread,
    Threads,
    Model,
    Effort,
    Mode,
    Usage,
    /// Name the thread so.
    Rename(String),
    /// Ask a side question; empty, only show the thread those are asked in.
    Aside(String),
    Changes,
    Artifacts,
    Reconnect,
}

const COMMANDS: [(&str, &str); 11] = [
    ("new", "Start a new thread"),
    ("threads", "Show another thread"),
    ("model", "Choose the agent and its model"),
    ("effort", "Choose how much the model thinks"),
    ("mode", "Choose what the agent may do without asking"),
    ("usage", "Show how full the context is, the plan's limits and what the thread used"),
    ("rename", "Name this thread"),
    ("btw", "Ask in a side thread that knows this one, without interrupting it"),
    ("diff", "Show what is changed"),
    ("artifacts", "Show the artifacts, images, subagents, threads and changed files"),
    ("reconnect", "Start the agent again on the next message"),
];

/// The commands that can be typed: the chat's own, then those of the thread's agent
/// (`agents`) that it does not have.
pub fn offered(agents: Vec<SlashCommandInfo>) -> Vec<SlashCommandInfo> {
    let own = COMMANDS.map(|(name, description)| SlashCommandInfo { name: name.into(), description: description.into(), builtin: true, ..Default::default() });
    let others = agents.into_iter().filter(|command| COMMANDS.iter().all(|(name, _)| *name != command.name));
    own.into_iter().chain(others).collect()
}

/// The command `message` is, when it is one of the chat's own.
pub fn command_in(message: &str) -> Option<Command> {
    if let Some(question) = asides::question_in(message) {
        return Some(Command::Aside(question.to_owned()));
    }
    let typed = message.trim().strip_prefix('/')?;
    let (name, argument) = typed.split_once(char::is_whitespace).unwrap_or((typed, ""));
    let command = match (name, argument.trim()) {
        ("rename", title) => Command::Rename(title.to_owned()),
        (_, argument) if !argument.is_empty() => return None,
        ("new", _) => Command::NewThread,
        ("threads", _) => Command::Threads,
        ("model", _) => Command::Model,
        ("effort", _) => Command::Effort,
        ("mode", _) => Command::Mode,
        ("usage", _) => Command::Usage,
        ("diff", _) => Command::Changes,
        ("artifacts", _) => Command::Artifacts,
        ("reconnect", _) => Command::Reconnect,
        _ => return None,
    };
    Some(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_whole_command_is_the_chats() {
        assert_eq!(command_in(" /model "), Some(Command::Model));
        assert_eq!(command_in("/rename Fix the build"), Some(Command::Rename("Fix the build".into())));
        assert_eq!(command_in("/btw why a mutex?"), Some(Command::Aside("why a mutex?".into())));
        assert_eq!(command_in("/model opus"), None);
        assert_eq!(command_in("/compact"), None);
        assert_eq!(command_in("a /new one"), None);
    }

    #[test]
    fn every_command_offered_does_something() {
        assert!(offered(Vec::new()).iter().all(|command| command_in(&format!("/{}", command.name)).is_some()));
    }

    #[test]
    fn the_agents_commands_follow_the_chats_which_hide_theirs_of_the_same_name() {
        let agents = ["usage", "compact"].map(|name| SlashCommandInfo { name: name.into(), ..Default::default() });
        let offered = offered(agents.to_vec());
        assert_eq!(offered.iter().filter(|command| command.name == "usage").count(), 1);
        assert_eq!(offered.last().unwrap().name, "compact");
    }
}
