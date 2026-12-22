//! The plugins of the app, found by the kind of project they open.

use std::future::ready;
use std::path::Path;
use std::sync::Arc;

use serde_json::Value;

use super::folder::FolderPlugin;
use super::remote::{Opening, RemotePlugin, RemotePlugins};
use super::view::{Form, FormValues, PluginFuture};
use super::{Capabilities, ConfiguredThread, FOLDER_KIND, ProjectPlugin, ThreadChoices, ThreadContext, discovery, icons, make, thread_workspace};
use crate::project::Project;

/// The plugins the app registered when it started.
pub struct Plugins {
    projects: Vec<Box<dyn ProjectPlugin>>,
    markers: Arc<discovery::Markers>,
    remotes: RemotePlugins,
}

impl Plugins {
    pub fn new(projects: Vec<Box<dyn ProjectPlugin>>, remotes: Vec<Box<dyn RemotePlugin>>) -> Self {
        let mut markers = discovery::Markers::default();
        markers.register(make::KIND, &make::MARKERS);
        for plugin in &projects {
            markers.register(plugin.kind(), plugin.markers());
        }
        Self { projects, markers: markers.into(), remotes: RemotePlugins::new(remotes) }
    }

    /// The project plugins.
    pub fn iter(&self) -> impl Iterator<Item = &dyn ProjectPlugin> {
        self.projects.iter().map(|p| p.as_ref())
    }

    /// What the projects of some plugin, or a plain folder, have.
    pub fn capabilities(&self) -> Capabilities {
        self.iter().fold(Capabilities::default(), |all, plugin| all.union(plugin.capabilities()))
    }

    /// Whether projects of `kind` work in their folder's files; those of a kind no plugin
    /// opens are not looked into.
    pub fn works_in_files(&self, kind: &str) -> bool {
        self.of_kind(kind).is_ok_and(|plugin| plugin.capabilities().files)
    }

    /// How the projects of each plugin are drawn.
    pub fn looks(&self) -> Vec<icons::KindLook> {
        self.iter().map(icons::KindLook::of).collect()
    }

    pub fn remotes(&self) -> &RemotePlugins {
        &self.remotes
    }

    /// What the plugins' menu entries that open a project file (`Open .net Solution...`) open.
    pub fn project_file_openings(&self) -> Vec<Opening> {
        self.iter().filter_map(|plugin| plugin.open_label().map(|label| Opening::ProjectFile { kind: plugin.kind().to_string(), label: label.to_string() })).collect()
    }

    /// The kind of project `path` opens as: the kind of the plugin that claims it, else a folder.
    pub fn kind_of(&self, path: &Path) -> &'static str {
        self.iter().find(|p| p.claims(path)).map_or(FOLDER_KIND, |p| p.kind())
    }

    /// The plugin of `kind` projects; a plain folder's for [`FOLDER_KIND`].
    pub fn of_kind(&self, kind: &str) -> anyhow::Result<&dyn ProjectPlugin> {
        if kind == FOLDER_KIND {
            return Ok(&FolderPlugin);
        }
        self.iter().find(|plugin| plugin.kind() == kind).ok_or_else(|| anyhow::anyhow!("code-code has no plugin for {kind} projects"))
    }

    /// Open `path` as a project of `kind`.
    pub fn open(&self, path: &Path, kind: &str) -> anyhow::Result<Project> {
        let plugin = self.of_kind(kind)?;
        let mut project = Project::new(plugin.kind(), plugin.open(path)?);
        project.markers = self.markers.clone();
        Ok(project)
    }

    /// The plugins whose projects are made from a form, with their forms.
    pub fn creation_forms(&self) -> Vec<(&'static str, Form)> {
        self.iter().filter_map(|plugin| plugin.maker().map(|maker| (plugin.kind(), maker.creation_form()))).collect()
    }

    /// What a new chat thread of the project at `path`, of `kind`, can work in, checked.
    pub fn thread_choices(&self, path: &Path, kind: &str) -> PluginFuture<ThreadChoices> {
        let choices = match self.of_kind(kind) {
            Ok(plugin) => plugin.thread_choices(path),
            Err(error) => return Box::pin(ready(Err(error))),
        };
        Box::pin(async move {
            let choices = choices.await?;
            choices.validate()?;
            Ok(choices)
        })
    }

    /// Check `values` typed for choice `choice` of a new thread of the project at
    /// `path`, of `kind`, and say what the thread keeps of them. `choices` are what the
    /// project offers now, just listed: a plugin may have changed since the user chose.
    pub fn configure_thread(&self, path: &Path, kind: &str, choices: &ThreadChoices, choice: &str, values: &FormValues) -> PluginFuture<ConfiguredThread> {
        let Some(offered) = choices.get(choice) else {
            let error = anyhow::anyhow!("This project's threads can no longer work in \"{choice}\"");
            return Box::pin(ready(Err(error)));
        };
        if let Err(error) = thread_workspace::ensure_choosable(offered, values) {
            return Box::pin(ready(Err(error)));
        }
        match self.of_kind(kind) {
            Ok(plugin) => plugin.configure_thread(path, offered, values),
            Err(error) => Box::pin(ready(Err(error))),
        }
    }

    /// The model of the project at `path`, of `kind`, for a thread that has one of its
    /// own ([`Provisioning::NewInstance`](super::thread_workspace::Provisioning::NewInstance)).
    pub fn open_thread(&self, path: &Path, kind: &str, context: &ThreadContext) -> anyhow::Result<Project> {
        let plugin = self.of_kind(kind)?;
        Ok(Project::new(plugin.kind(), plugin.open_thread(path, context)?))
    }

    /// The agent tools of every plugin, with the kind of project each one is for.
    pub fn agent_tools(&self) -> Vec<(&'static str, Value)> {
        self.iter().flat_map(|p| p.agent_tools().into_iter().map(move |tool| (p.kind(), tool))).collect()
    }
}
