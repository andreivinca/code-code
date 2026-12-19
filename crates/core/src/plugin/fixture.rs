//! A plugin made for tests, which only they register: projects of a kind no real plugin
//! has (`notebook`), whose threads each work in a model of their own. Two choices, one of
//! which asks for a required setting, show that a plugin adds what a thread works in
//! without a case of its own in the engine, MCP or another machine.
//!
//! A notebook is a folder holding a `notebook.txt`. Its model says which thread and
//! choice it was opened for in its agent brief, and keeps a count of the pages it
//! "wrote" ([`PAGE_TOOL`]), so tests tell two models at one path apart.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::thread_workspace::{ConfiguredThread, Provisioning, ThreadChoice, ThreadChoices, ThreadContext, ThreadSettings};
use super::view::{FieldKind, Form, FormField, FormValues, PluginFuture};
use super::{ProjectModel, ProjectPlugin, Scan, ToolInstall};
use crate::{explorer, paths};

/// The kind of its projects.
pub const KIND: &str = "notebook";

/// The file that makes a folder a notebook.
pub const MARKER: &str = "notebook.txt";

/// The choice whose threads each get a blank model.
pub const SCRATCH: &str = "scratch";

/// The choice whose threads each get a model with a label the user types.
pub const SANDBOX: &str = "sandbox";

/// The id of the sandbox's required field.
pub const LABEL_FIELD: &str = "label";

/// The id of the sandbox's password, which its thread's settings never hold.
pub const KEY_FIELD: &str = "key";

/// The agent tool that adds a page to a model and answers how many it has.
pub const PAGE_TOOL: &str = "write_page";

pub struct NotebookPlugin;

impl ProjectPlugin for NotebookPlugin {
    fn kind(&self) -> &'static str {
        KIND
    }

    fn open_label(&self) -> Option<&'static str> {
        None
    }

    fn claims(&self, path: &Path) -> bool {
        path.is_dir() && path.join(MARKER).is_file()
    }

    fn markers(&self) -> &'static [super::Marker] {
        &[super::Marker::Name(MARKER)]
    }

    fn open(&self, path: &Path) -> anyhow::Result<Box<dyn ProjectModel>> {
        Ok(Box::new(Notebook::open(path, None)?))
    }

    fn icon(&self) -> &'static str {
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="5" y="3" width="14" height="18"/></svg>"##
    }

    fn missing_tools(&self) -> Option<ToolInstall> {
        None
    }

    fn agent_tools(&self) -> Vec<Value> {
        vec![json!({ "name": PAGE_TOOL, "description": "Add a page.", "inputSchema": { "type": "object", "properties": {} } })]
    }

    fn thread_choices(&self, _path: &Path) -> PluginFuture<ThreadChoices> {
        let scratch = ThreadChoice { id: SCRATCH.into(), label: "Scratch".into(), description: "A blank notebook of its own".into(), form: None, provisioning: Provisioning::NewInstance, unavailable: None };
        let form = Form { title: "Sandbox".into(), fields: vec![FormField::new(LABEL_FIELD, "Label", FieldKind::Text).required(), FormField::new(KEY_FIELD, "Key", FieldKind::Password)], submit: "Start".into(), test: None };
        let sandbox = ThreadChoice { id: SANDBOX.into(), label: "Sandbox".into(), description: "A labelled notebook of its own".into(), form: Some(form), provisioning: Provisioning::NewInstance, unavailable: None };
        Box::pin(std::future::ready(Ok(ThreadChoices { choices: vec![scratch, sandbox], default: SCRATCH.into(), agent_default: None })))
    }

    fn configure_thread(&self, _path: &Path, choice: &ThreadChoice, values: &FormValues) -> PluginFuture<ConfiguredThread> {
        let configured = match choice.id.as_str() {
            SANDBOX => {
                let label = values.get(LABEL_FIELD).cloned().unwrap_or_default();
                ConfiguredThread { settings: Some(ThreadSettings { version: 1, value: label.clone() }), label: Some(label) }
            }
            _ => ConfiguredThread::default(),
        };
        Box::pin(std::future::ready(Ok(configured)))
    }

    fn open_thread(&self, path: &Path, context: &ThreadContext) -> anyhow::Result<Box<dyn ProjectModel>> {
        Ok(Box::new(Notebook::open(path, Some(context.clone()))?))
    }
}

/// An open notebook: the original's, or a thread's own.
pub struct Notebook {
    dir: PathBuf,
    name: String,
    /// The thread it was opened for; `None` for the original.
    thread: Option<ThreadContext>,
    pages: usize,
}

impl Notebook {
    fn open(path: &Path, thread: Option<ThreadContext>) -> anyhow::Result<Self> {
        anyhow::ensure!(path.join(MARKER).is_file(), "{} is not a notebook", path.display());
        let dir = paths::canonical(path).unwrap_or_else(|| path.to_path_buf());
        Ok(Self { name: paths::file_name(&dir), dir, thread, pages: 0 })
    }
}

impl ProjectModel for Notebook {
    fn path(&self) -> &Path {
        &self.dir
    }

    fn dir(&self) -> &Path {
        &self.dir
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn noun(&self) -> &'static str {
        "Notebook"
    }

    fn explorer_title(&self) -> &'static str {
        "Pages"
    }

    fn scanner(&self) -> Box<dyn FnOnce() -> Scan + Send> {
        let dir = self.dir.clone();
        Box::new(move || Scan { root: explorer::scan_folder(&dir, &Default::default()), ignored: Vec::new(), ignored_files: Default::default() })
    }

    /// Which thread and choice it was opened for, and the settings it got.
    fn agent_brief(&self) -> Option<String> {
        Some(match &self.thread {
            Some(context) => {
                let settings = context.settings.as_ref().map_or(String::new(), |settings| settings.value.clone());
                format!("thread {} choice {} settings {settings}", context.thread, context.choice)
            }
            None => "original".to_string(),
        })
    }

    fn call_agent_tool(&mut self, name: &str, _args: &Value, _unsaved: &[PathBuf]) -> anyhow::Result<Value> {
        anyhow::ensure!(name == PAGE_TOOL, "A notebook has no tool {name}");
        self.pages += 1;
        Ok(json!({ "pages": self.pages, "brief": self.agent_brief() }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::{Plugins, Requester};
    use crate::runtime;

    fn notebook() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("code-code-notebook-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(MARKER), "").unwrap();
        dir
    }

    fn context(thread: &str, choice: &str, settings: Option<ThreadSettings>) -> ThreadContext {
        ThreadContext { thread: thread.into(), choice: choice.into(), settings }
    }

    #[test]
    fn a_plugin_s_choices_are_found_checked_and_opened_by_the_registry_alone() {
        let plugins = Plugins::new(vec![Box::new(NotebookPlugin)], Vec::new());
        let path = notebook();
        let choices = runtime::block_on(plugins.thread_choices(&path, KIND)).unwrap();
        assert_eq!(choices.choose(Requester::Person, None).unwrap().id, SCRATCH);
        assert_eq!(choices.choose(Requester::Agent, Some(SANDBOX)).unwrap().provisioning, Provisioning::NewInstance);
        assert!(choices.asks());

        let missing = runtime::block_on(plugins.configure_thread(&path, KIND, &choices, SANDBOX, &FormValues::new())).unwrap_err();
        assert!(missing.to_string().contains("Label is required"), "{missing}");
        assert!(runtime::block_on(plugins.configure_thread(&path, KIND, &choices, "vanished", &FormValues::new())).is_err());
        let values = FormValues::from([(LABEL_FIELD.to_string(), "draft".to_string())]);
        let configured = runtime::block_on(plugins.configure_thread(&path, KIND, &choices, SANDBOX, &values)).unwrap();
        assert_eq!(configured.label.as_deref(), Some("draft"));

        let mut first = plugins.open_thread(&path, KIND, &context("t1", SANDBOX, configured.settings)).unwrap();
        let mut second = plugins.open_thread(&path, KIND, &context("t2", SCRATCH, None)).unwrap();
        assert_eq!(first.path(), second.path());
        assert_eq!(first.model().agent_brief().as_deref(), Some("thread t1 choice sandbox settings draft"));
        assert_eq!(first.model_mut().call_agent_tool(PAGE_TOOL, &Value::Null, &[]).unwrap()["pages"], 1);
        assert_eq!(first.model_mut().call_agent_tool(PAGE_TOOL, &Value::Null, &[]).unwrap()["pages"], 2);
        assert_eq!(second.model_mut().call_agent_tool(PAGE_TOOL, &Value::Null, &[]).unwrap()["pages"], 1);
        let _ = std::fs::remove_dir_all(&path);
    }

    #[test]
    fn a_kind_no_plugin_opens_has_no_choices() {
        let plugins = Plugins::new(Vec::new(), Vec::new());
        assert!(runtime::block_on(plugins.thread_choices(Path::new("/nowhere"), KIND)).is_err());
        assert!(plugins.open_thread(Path::new("/nowhere"), KIND, &context("t", SCRATCH, None)).is_err());
    }
}
