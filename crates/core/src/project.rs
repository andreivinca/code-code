//! An open project: its kind, and the model of it the kind's plugin made (or
//! the plain folder's). The kind decides what the IDE offers for it; files,
//! git, search and terminals work in every kind.

use std::path::Path;

use crate::plugin::ProjectModel;

pub struct Project {
    kind: &'static str,
    model: Box<dyn ProjectModel>,
    pub(crate) make: crate::plugin::make::Make,
    pub(crate) markers: std::sync::Arc<crate::plugin::discovery::Markers>,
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
}
