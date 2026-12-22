//! What each kind of tool acts on and needs, which decides who is offered it and where a
//! call of it goes.

use code_code_core::plugin::Capabilities;
use strum::{EnumIter, IntoEnumIterator as _};

/// What the tools of one kind share ([`super::Tool::class`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Class {
    pub scope: Scope,
    /// What a project needs to take the tool; `None` when every project does.
    pub needs: Option<Feature>,
    /// Whether it only changes what a person sees.
    pub ui: bool,
}

impl Class {
    /// The list of projects, the machines, code-code's own settings, the artifacts.
    pub const GLOBAL: Class = Class::new(Scope::Global, None);
    /// A project's entry in the list.
    pub const ENTRY: Class = Class::new(Scope::Entry, None);
    /// A project's chat and configuration.
    pub const PROJECT: Class = Class::new(Scope::Owner, None);
    /// The Git checkouts of a project of files.
    pub const CHECKOUTS: Class = Class::new(Scope::Owner, Some(Feature::Files));
    /// A workspace of any project.
    pub const WORKSPACE: Class = Class::new(Scope::Workspace, None);
    /// The files of a workspace, and what is read from them: symbols, problems, Git changes.
    pub const FILES: Class = Class::new(Scope::Workspace, Some(Feature::Files));
    /// Building, running and debugging.
    pub const RUNS: Class = Class::new(Scope::Workspace, Some(Feature::Runs));
    /// The bottom panel and its terminals.
    pub const TERMINALS: Class = Class::new(Scope::Workspace, Some(Feature::Terminals));
    /// The tree shown in place of the files.
    pub const TREE: Class = Class::new(Scope::Workspace, Some(Feature::Tree));
    /// Texts that run.
    pub const QUERIES: Class = Class::new(Scope::Workspace, Some(Feature::Queries));
    /// A plugin's grids and texts.
    pub const VIEWS: Class = Class::new(Scope::Workspace, Some(Feature::Views));
    /// A plugin's grids and texts, as this machine shows them.
    pub const SHOWN_VIEWS: Class = Class::new(Scope::Replica, Some(Feature::Views));

    const fn new(scope: Scope, needs: Option<Feature>) -> Self {
        Self { scope, needs, ui: false }
    }

    /// The same for a UI tool.
    pub const fn ui(self) -> Self {
        Self { ui: true, ..self }
    }
}

/// What a tool acts on ([`Tool::scope`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// No project: the list of projects, machines, settings, artifacts.
    Global,
    /// A project's entry in this machine's list (closing it, moving it), wherever the
    /// project runs.
    Entry,
    /// A project as its chat and its configuration know it: the original, whichever
    /// workspace the caller's thread works in. A remote project's machine runs the call.
    Owner,
    /// One of a project's workspaces: the one the caller's thread works in, else the
    /// original. A remote project's machine runs the call.
    Workspace,
    /// What one of a project's workspaces shows, read here: a remote project's from
    /// its copy on this machine.
    Replica,
}

impl Scope {
    /// Whether a call for a remote project runs on that project's machine.
    pub fn runs_where_its_project_does(self) -> bool {
        matches!(self, Scope::Owner | Scope::Workspace)
    }
}

/// What a project has that some tools need ([`Tool::needs`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter)]
pub enum Feature {
    /// Files, in the explorer.
    Files,
    /// A run menu: it builds, runs and debugs.
    Runs,
    /// A tree in place of the files (a server's databases).
    Tree,
    /// Texts that run (queries).
    Queries,
    /// Its plugin's grids and texts (rows, designs, results).
    Views,
    /// Terminals, in the bottom panel.
    Terminals,
}

impl Feature {
    /// What a project showing `shown` has.
    pub fn of(shown: Shown) -> Vec<Feature> {
        let has = |feature: &Feature| match feature {
            Feature::Files => shown.files,
            Feature::Runs => shown.run_menu,
            Feature::Tree => shown.tree,
            Feature::Queries => shown.queries,
            Feature::Views => shown.tree || shown.queries,
            Feature::Terminals => shown.terminals,
        };
        Feature::iter().filter(has).collect()
    }

    /// What some project can have, when the plugins registered can show `capabilities`
    /// besides files: every project of files has files, a run menu and terminals.
    pub fn offered(capabilities: Capabilities) -> Vec<Feature> {
        Self::of(Shown { files: true, run_menu: true, terminals: true, tree: capabilities.tree, queries: capabilities.runs_text })
    }

    /// What a project lacking it lacks, as an error says it.
    pub fn noun(self) -> &'static str {
        match self {
            Feature::Files => "files",
            Feature::Runs => "run menu",
            Feature::Tree => "tree in place of files",
            Feature::Queries => "documents that run",
            Feature::Views => "views",
            Feature::Terminals => "terminals",
        }
    }
}

/// What a project shows, which its [`Feature`]s follow from.
pub struct Shown {
    pub files: bool,
    pub run_menu: bool,
    pub terminals: bool,
    /// A tree in place of the files.
    pub tree: bool,
    /// Texts that run.
    pub queries: bool,
}
