//! An open project: its kind, and the model of it the kind's plugin made (or
//! the plain folder's). The kind decides what the IDE offers for it; files,
//! git, search and terminals work in every kind. The Make targets of its folder
//! run beside what its model runs, whatever its kind.

use std::path::Path;
use std::sync::Arc;

use crate::plugin::discovery::Markers;
use crate::plugin::make::{self, Make};
use crate::plugin::{BuildPlan, BuildScope, ProjectModel, RunMenu, Settings, StartPlan};

pub struct Project {
    kind: &'static str,
    model: Box<dyn ProjectModel>,
    make: Make,
    pub(crate) markers: Arc<Markers>,
}

/// What starting a project does, as the choice in its run menu says.
pub(crate) enum Start {
    /// Run `task` in a terminal; `stop` ends what it started, when the user chose a task for that.
    Task { task: BuildPlan, stop: Option<BuildPlan> },
    /// Build it, then start its apps.
    Apps(StartPlan),
}

impl Project {
    pub fn new(kind: &'static str, model: Box<dyn ProjectModel>) -> Self {
        Self { kind, model, make: Default::default(), markers: Default::default() }
    }

    /// The kind of project, as agents see it: `dotnet`, `folder`.
    pub fn kind(&self) -> &'static str {
        self.kind
    }

    /// What was opened: a project file, or the folder.
    pub fn path(&self) -> &Path {
        self.model.path()
    }

    /// The folder holding the project's files.
    pub fn dir(&self) -> &Path {
        self.model.dir()
    }

    pub fn name(&self) -> &str {
        self.model.name()
    }

    pub fn model(&self) -> &dyn ProjectModel {
        self.model.as_ref()
    }

    pub fn model_mut(&mut self) -> &mut dyn ProjectModel {
        self.model.as_mut()
    }

    /// Bring back the choices `saved` keeps of it.
    pub(crate) fn restore(&mut self, saved: &Settings) {
        self.model.restore(saved);
        self.make.restore(saved);
    }

    /// Keep its choices in `saved`.
    pub(crate) fn save(&self, saved: &mut Settings) {
        self.model.save(saved);
        self.make.save(saved);
    }

    /// Whether there is something to build or start in it.
    pub(crate) fn can_run(&self) -> bool {
        self.make.has_targets() || self.model.run_menu().is_some()
    }

    /// What it can build and start, and what is chosen; `None` when nothing can.
    pub(crate) fn run_menu(&self) -> Option<RunMenu> {
        self.make.menu(self.model.run_menu())
    }

    /// Choose, for each run menu section named, the choice given (its id or label): all
    /// of them, or none when one is wrong.
    pub(crate) fn select_run_options(&mut self, options: &[(String, String)]) -> anyhow::Result<()> {
        if options.iter().any(|(section, _)| make::is_section(section)) {
            return self.make.select(self.model.run_menu().is_some(), options);
        }
        self.model.select(options)?;
        self.make.native_selected();
        Ok(())
    }

    /// What starting it does.
    pub(crate) fn plan_start(&self) -> anyhow::Result<Start> {
        match self.make.plan(self.dir(), self.model.run_menu().is_some(), false)? {
            Some((task, stop)) => Ok(Start::Task { task, stop }),
            None => self.model.start_plan().map(Start::Apps),
        }
    }

    /// What building `scope` of it runs.
    pub(crate) fn plan_build(&self, scope: &BuildScope, rebuild: bool) -> anyhow::Result<BuildPlan> {
        match self.make.plan(self.dir(), self.model.run_menu().is_some(), true)? {
            Some((task, _)) => Ok(task),
            None => self.model.build_plan(scope, rebuild),
        }
    }

    /// Whether its Make targets are read from the file at `path`.
    pub(crate) fn reads_make_from(&self, path: &Path) -> bool {
        make::matches(path) && path.parent() == Some(self.dir())
    }

    /// Start reading its Make targets again; which reading it is, for
    /// [`Self::take_make_targets`]. `None` when it runs no commands.
    pub(crate) fn begin_make_reading(&mut self) -> Option<u64> {
        self.model.has_terminals().then(|| self.make.begin_reading())
    }

    /// Take the Make `targets` that the reading `reading` found, unless a later one began;
    /// whether they changed.
    pub(crate) fn take_make_targets(&mut self, reading: u64, targets: Vec<String>) -> bool {
        self.make.take(reading, targets)
    }
}
