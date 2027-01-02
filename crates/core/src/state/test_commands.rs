//! The commands the user gave a project to run its tests with, beside those its plugin knows,
//! and which of them all runs.

use serde::{Deserialize, Serialize};

/// The test commands added to a project, and the one that runs its tests.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddedTestCommands {
    #[serde(default)]
    pub added: Vec<String>,
    /// The one that runs unless a run names another; `None` for the usual one of the project's kind.
    #[serde(default)]
    pub chosen: Option<String>,
}

/// What to do with the commands that test a project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TestCommandChange {
    /// Run the tests with `command` from now on, adding it when it is new: in place of the added
    /// one `replaces`, when given.
    Choose { command: String, replaces: Option<String> },
    /// Forget this added one. The usual one runs when it was chosen.
    Remove(String),
}

impl AddedTestCommands {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Carry out `change`; `known` are the commands the project's plugin knows, the usual one first.
    pub fn change(&mut self, change: TestCommandChange, known: &[String]) -> anyhow::Result<()> {
        match change {
            TestCommandChange::Choose { command, replaces } => {
                let command = command.trim();
                anyhow::ensure!(!command.is_empty(), "The command cannot be empty");
                let place = match replaces {
                    Some(replaced) => self.take(&replaced)?,
                    None => self.added.len(),
                };
                if !known.iter().chain(&self.added).any(|known| known == command) {
                    self.added.insert(place, command.to_string());
                }
                self.chosen = (known.first().map(String::as_str) != Some(command)).then(|| command.to_string());
            }
            TestCommandChange::Remove(command) => {
                self.take(&command)?;
                self.chosen = self.chosen.take().filter(|chosen| *chosen != command);
            }
        }
        Ok(())
    }

    /// Take the added `command` out; the place it had.
    fn take(&mut self, command: &str) -> anyhow::Result<usize> {
        let place = self.added.iter().position(|added| added == command).ok_or_else(|| anyhow::anyhow!("`{command}` was not added to the project's test commands"))?;
        self.added.remove(place);
        Ok(place)
    }
}

#[cfg(test)]
mod tests {
    use super::{AddedTestCommands, TestCommandChange};

    fn change(commands: &mut AddedTestCommands, change: TestCommandChange) -> anyhow::Result<()> {
        commands.change(change, &["cargo test".to_string()])
    }

    fn choose(command: &str, replaces: Option<&str>) -> TestCommandChange {
        TestCommandChange::Choose { command: command.into(), replaces: replaces.map(str::to_string) }
    }

    #[test]
    fn a_command_is_added_once_changed_in_its_place_and_removed() {
        let mut commands = AddedTestCommands::default();
        for command in ["cargo test -p a", " cargo test -p b ", "cargo test -p a"] {
            change(&mut commands, choose(command, None)).unwrap();
        }
        assert_eq!((commands.added.as_slice(), commands.chosen.as_deref()), (&["cargo test -p a".to_string(), "cargo test -p b".to_string()][..], Some("cargo test -p a")));
        change(&mut commands, choose("cargo test -p c", Some("cargo test -p a"))).unwrap();
        assert_eq!((commands.added.as_slice(), commands.chosen.as_deref()), (&["cargo test -p c".to_string(), "cargo test -p b".to_string()][..], Some("cargo test -p c")));
        change(&mut commands, TestCommandChange::Remove("cargo test -p b".into())).unwrap();
        assert_eq!(commands.chosen.as_deref(), Some("cargo test -p c"), "another one was removed");
        change(&mut commands, TestCommandChange::Remove("cargo test -p c".into())).unwrap();
        assert!(commands.is_empty());
    }

    #[test]
    fn the_usual_command_is_chosen_by_choosing_none_and_cannot_be_removed() {
        let mut commands = AddedTestCommands::default();
        change(&mut commands, choose("cargo nextest run", None)).unwrap();
        change(&mut commands, choose("cargo test", None)).unwrap();
        assert_eq!((commands.added.len(), commands.chosen.as_deref()), (1, None));
        assert!(change(&mut commands, TestCommandChange::Remove("cargo test".into())).is_err());
        assert!(change(&mut commands, choose("  ", None)).is_err());
        assert!(change(&mut commands, choose("make test", Some("cargo test"))).is_err());
        assert_eq!(commands.added, ["cargo nextest run"]);
    }
}
