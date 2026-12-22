//! What a plugin hands the engine to build, run and debug its project: the run
//! menu's choices, the build's command, the apps F5 starts, and how to start
//! each one under its debugger.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Settings;

/// The title of the run menu section that chooses what F5 starts.
pub const STARTUP_TITLE: &str = "Startup";

/// A program and its arguments, run in a terminal.
pub struct CommandLine {
    pub program: String,
    pub args: Vec<String>,
}

impl CommandLine {
    /// The program at `program` (or of that name, on the `PATH`) with `args`.
    pub fn new(program: impl AsRef<Path>, args: Vec<String>) -> Self {
        Self { program: program.as_ref().to_string_lossy().into_owned(), args }
    }
}

/// The toolbar's run menu: what F5 starts, and the choices of how.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunMenu {
    /// What F5 starts (`Api`, a startup profile's name).
    pub label: String,
    /// How it starts (`https · Debug`).
    pub detail: String,
    pub sections: Vec<RunSection>,
}

/// How many choices of a section with featured ones a menu lists.
const MENU_CHOICES: usize = 8;

/// A titled part of the run menu ("Startup", "Configuration").
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunSection {
    pub title: String,
    /// Groups of choices, with a separator between groups.
    pub groups: Vec<Vec<RunChoice>>,
    /// The ids of the choices a menu lists when there are too many to list them all
    /// ([`RunSection::is_long`]); empty in a section that always lists all.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub featured: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunChoice {
    /// What [`super::ProjectModel::select`] takes.
    pub id: String,
    pub label: String,
    pub checked: bool,
}

impl RunSection {
    /// A section whose choices are one group.
    pub fn single(title: &str, choices: Vec<RunChoice>) -> Self {
        Self { title: title.into(), groups: vec![choices], featured: Vec::new() }
    }

    /// A section of several groups of choices; the empty ones are left out.
    pub fn grouped(title: &str, groups: impl IntoIterator<Item = Vec<RunChoice>>) -> Self {
        Self { title: title.into(), groups: groups.into_iter().filter(|group| !group.is_empty()).collect(), featured: Vec::new() }
    }

    pub fn choices(&self) -> impl Iterator<Item = &RunChoice> {
        self.groups.iter().flatten()
    }

    /// Whether a menu lists only its [`RunSection::short_list`], beside a way to search
    /// all its choices.
    pub fn is_long(&self) -> bool {
        !self.featured.is_empty() && self.choices().count() > MENU_CHOICES
    }

    /// The featured choices, and the one chosen.
    pub fn short_list(&self) -> impl Iterator<Item = &RunChoice> {
        self.choices().filter(|choice| choice.checked || self.featured.contains(&choice.id))
    }
}

/// The error of [`super::ProjectModel::select`] for a `section` the run menu does
/// not have; `titles` are the ones it has.
pub fn unknown_section(section: &str, titles: &[&str]) -> anyhow::Error {
    anyhow::anyhow!("Unknown run option '{section}' (have: {})", titles.join(", "))
}

/// The text saved under `key`, if one is.
pub fn saved_text<'a>(saved: &'a Settings, key: &str) -> Option<&'a str> {
    saved.get(key).and_then(Value::as_str)
}

/// Save `value` under `key`; nothing stays saved there when it is `None`.
pub fn save_text(settings: &mut Settings, key: &str, value: Option<&str>) {
    match value {
        Some(value) => settings.insert(key.into(), Value::String(value.into())),
        None => settings.remove(key),
    };
}

/// How a project is built, for the toolchains that have just these two ways.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Configuration {
    Debug,
    Release,
}

impl Configuration {
    /// The title of the run menu section that chooses it.
    pub const TITLE: &'static str = "Configuration";

    /// What it is saved under.
    const KEY: &'static str = "configuration";

    /// Both, in the run menu's order.
    const ALL: [Self; 2] = [Self::Debug, Self::Release];

    /// Its name, in the run menu and as it is saved.
    pub fn name(self) -> &'static str {
        match self {
            Self::Debug => "Debug",
            Self::Release => "Release",
        }
    }

    /// The configuration `choice` names, without case.
    pub fn named(choice: &str) -> anyhow::Result<Self> {
        let found = Self::ALL.into_iter().find(|configuration| configuration.name().eq_ignore_ascii_case(choice));
        found.ok_or_else(|| anyhow::anyhow!("Unknown configuration '{choice}' (have: {}, {})", Self::Debug.name(), Self::Release.name()))
    }

    /// The configuration saved with the project, if one of these two was.
    pub fn restore(saved: &Settings) -> Option<Self> {
        let name = saved_text(saved, Self::KEY)?;
        Self::ALL.into_iter().find(|configuration| configuration.name() == name)
    }

    /// Save it with the project.
    pub fn save(self, settings: &mut Settings) {
        save_text(settings, Self::KEY, Some(self.name()));
    }

    /// The run menu's section that chooses it, with this one checked.
    pub fn section(self) -> RunSection {
        let choices = Self::ALL.map(|configuration| RunChoice { id: configuration.name().into(), label: configuration.name().into(), checked: configuration == self }).to_vec();
        RunSection::single(Self::TITLE, choices)
    }
}

/// What F5 starts in a project of programs built in a [`Configuration`]: what its run menu
/// has chosen, kept with the project.
#[derive(Clone, Debug, PartialEq)]
pub struct ProgramChoice {
    /// The program the user chose, by its choice id; it may since have gone.
    pub startup: Option<String>,
    pub configuration: Configuration,
}

impl Default for ProgramChoice {
    fn default() -> Self {
        Self { startup: None, configuration: Configuration::Debug }
    }
}

impl ProgramChoice {
    /// What the chosen program is saved under.
    const KEY: &'static str = "startup";

    /// What was saved with the project; the configuration stays as it is when none was.
    pub fn restore(&mut self, saved: &Settings) {
        self.startup = saved_text(saved, Self::KEY).map(str::to_string);
        if let Some(configuration) = Configuration::restore(saved) {
            self.configuration = configuration;
        }
    }

    /// Save it with the project.
    pub fn save(&self, settings: &mut Settings) {
        save_text(settings, Self::KEY, self.startup.as_deref());
        self.configuration.save(settings);
    }

    /// It with `choices` of the run menu made, all or none ([`super::ProjectModel::select`]);
    /// `program` finds the choice id of the program a choice names.
    pub fn choosing(&self, choices: &[(String, String)], program: impl Fn(&str) -> anyhow::Result<String>) -> anyhow::Result<Self> {
        let mut chosen = self.clone();
        for (section, choice) in choices {
            if section.eq_ignore_ascii_case(STARTUP_TITLE) {
                chosen.startup = Some(program(choice)?);
            } else if section.eq_ignore_ascii_case(Configuration::TITLE) {
                chosen.configuration = Configuration::named(choice)?;
            } else {
                return Err(unknown_section(section, &[STARTUP_TITLE, Configuration::TITLE]));
            }
        }
        Ok(chosen)
    }
}

/// What a build covers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BuildScope {
    /// The whole project.
    All,
    /// What F5 starts (the whole project when nothing is chosen).
    Startup,
    /// The part of the project an explorer row stands for.
    Row(String),
}

/// A build: its command, and the folder it runs in.
pub struct BuildPlan {
    pub command: CommandLine,
    pub dir: PathBuf,
}

/// What F5 does: build, then start the apps.
pub struct StartPlan {
    /// What runs before the apps start; `None` when they start at once.
    pub build: Option<BuildPlan>,
    pub apps: Vec<App>,
}

/// An app F5 starts once the build succeeds.
pub struct App {
    pub name: String,
    pub dir: PathBuf,
    /// How it runs without the debugger.
    pub run: CommandLine,
    /// The page to open once it accepts connections.
    pub browser_url: Option<String>,
    /// How it starts under the debugger.
    pub debug: DebugSetup,
}

impl App {
    /// The app that is the program at `program`, run without arguments.
    pub fn of_program(name: String, dir: PathBuf, program: &Path, debug: DebugSetup) -> Self {
        Self { name, dir, run: CommandLine::new(program, Vec::new()), browser_url: None, debug }
    }
}

/// Getting ready to debug an app.
pub struct DebugSetup {
    /// What its output tab says while this takes long (a download).
    pub notice: Option<String>,
    /// Finds (or installs) the debugger and says what it launches. Blocks, so
    /// the engine calls it off the UI thread.
    pub prepare: Box<dyn FnOnce() -> anyhow::Result<DebugLaunch> + Send>,
}

impl DebugSetup {
    /// `prepare`, with `notice` shown while it installs the debugger `find` does not find.
    pub fn new(find: fn() -> Option<PathBuf>, notice: &str, prepare: impl FnOnce() -> anyhow::Result<DebugLaunch> + Send + 'static) -> Self {
        Self { notice: find().is_none().then(|| notice.to_string()), prepare: Box::new(prepare) }
    }
}

/// A debug adapter, and the app it launches.
pub struct DebugLaunch {
    pub adapter: DebugAdapter,
    /// The `adapterID` of the `initialize` request.
    pub adapter_id: String,
    /// The arguments of the `launch` request.
    pub launch: Value,
    /// The exception breakpoint filters to set (`user-unhandled`).
    pub exception_filters: Vec<String>,
    /// The scopes of a frame whose variables are not shown, by name (CodeLLDB's
    /// registers and the program's globals).
    pub skipped_scopes: Vec<String>,
}

/// How the engine talks to a debug adapter.
pub enum DebugAdapter {
    /// A program that speaks the protocol on its stdin and stdout.
    Stdio { program: PathBuf, args: Vec<String> },
    /// A program that listens on `port` of `127.0.0.1` (its `args` say so). Every
    /// debug session is a connection of its own: the app's, and those the adapter
    /// asks for with `startDebugging` (the processes the app starts).
    Server { program: PathBuf, args: Vec<String>, port: u16 },
}

/// An error or warning a build printed.
#[derive(Debug, Clone, PartialEq)]
pub struct Diagnostic {
    pub file: PathBuf,
    pub line: usize,
    pub column: usize,
    pub is_error: bool,
    pub code: String,
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `run` with `choices` made, in a project whose one program is `app`.
    fn choosing(run: &ProgramChoice, choices: &[(&str, &str)]) -> anyhow::Result<ProgramChoice> {
        let choices: Vec<_> = choices.iter().map(|(section, choice)| (section.to_string(), choice.to_string())).collect();
        run.choosing(&choices, |name| {
            anyhow::ensure!(name == "app", "no program '{name}'");
            Ok("app/app".to_string())
        })
    }

    #[test]
    fn a_programs_choices_are_made_all_or_none_and_saved() {
        let run = ProgramChoice::default();
        let release = choosing(&run, &[("startup", "app"), ("Configuration", "release")]).unwrap();
        assert_eq!(release, ProgramChoice { startup: Some("app/app".into()), configuration: Configuration::Release });
        assert!(choosing(&run, &[("Configuration", "Release"), ("Startup", "other")]).is_err());
        assert!(choosing(&run, &[("Profile", "x")]).unwrap_err().to_string().contains("have: Startup, Configuration"));

        let mut settings = Settings::new();
        release.save(&mut settings);
        let mut restored = ProgramChoice::default();
        restored.restore(&settings);
        assert_eq!(restored, release);
    }
}
