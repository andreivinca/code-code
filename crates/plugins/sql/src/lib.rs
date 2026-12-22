//! The SQL Server plugin of code-code: a PostgreSQL or Microsoft SQL Server server is a
//! project, added from a form. Its databases, their tables, views, procedures, functions,
//! columns, keys and indexes are the right panel's tree; queries are scratch documents
//! that run in one of its databases, their results tabs of the bottom panel; a table's
//! rows and its design are grids that are edited, then applied.

mod actions;
mod completion;
mod design;
mod drivers;
mod editing;
mod model;
mod results;
mod session;
mod settings;
mod tree;
mod view_key;

use std::path::{Path, PathBuf};

use code_code_core::plugin::view::{Form, FormValues, PluginFuture};
use code_code_core::plugin::{Capabilities, ProjectMaker, ProjectModel, ProjectPlugin, Provisioning, ThreadChoice, ThreadChoices, ToolInstall};

use model::SqlProject;
use settings::{SETTINGS_FILE, ServerSettings, server_form};

/// The id of a thread's own session, the one workspace a SQL server's threads work in.
const SESSION_CHOICE: &str = "session";

/// The icon of its projects: a database, drawn as a cylinder.
const ICON: &str = include_str!("icon.svg");

pub struct SqlPlugin;

impl ProjectPlugin for SqlPlugin {
    fn kind(&self) -> &'static str {
        "sql"
    }

    /// Servers are added from a form, not opened.
    fn open_label(&self) -> Option<&'static str> {
        None
    }

    /// The folder code-code keeps a server's settings in.
    fn claims(&self, path: &Path) -> bool {
        path.is_dir() && path.join(SETTINGS_FILE).is_file()
    }

    fn open(&self, path: &Path) -> anyhow::Result<Box<dyn ProjectModel>> {
        Ok(Box::new(SqlProject::open(path)?))
    }

    fn icon(&self) -> &'static str {
        ICON
    }

    /// Its databases in place of files, and queries that run; its folder holds only its
    /// settings.
    fn capabilities(&self) -> Capabilities {
        Capabilities { files: false, tree: true, runs_text: true }
    }

    /// A session of its own for each thread: its query tabs, results, tree and connections,
    /// on the same server, with the same login. The databases are the same for everyone.
    fn thread_choices(&self, _path: &Path) -> PluginFuture<ThreadChoices> {
        let description = "Its own query tabs, results and connections, to the same server with the same login: what it changes in the databases, everyone sees";
        let session = ThreadChoice { id: SESSION_CHOICE.into(), label: "Own session".into(), description: description.into(), form: None, provisioning: Provisioning::NewInstance, unavailable: None };
        Box::pin(std::future::ready(Ok(ThreadChoices { choices: vec![session], default: SESSION_CHOICE.into(), agent_default: None })))
    }

    /// The drivers are part of code-code.
    fn missing_tools(&self) -> Option<ToolInstall> {
        None
    }

    /// Servers are added from a form.
    fn maker(&self) -> Option<&dyn ProjectMaker> {
        Some(self)
    }
}

impl ProjectMaker for SqlPlugin {
    fn creation_form(&self) -> Form {
        server_form("Add SQL Server", "Add", &FormValues::new())
    }

    /// Connect and list the databases.
    fn test_form(&self, values: &FormValues) -> PluginFuture<String> {
        let form = ServerSettings::from_form(values);
        Box::pin(async move {
            let (settings, password) = form?;
            session::try_server(settings.config, password).await
        })
    }

    fn create(&self, values: &FormValues) -> anyhow::Result<PathBuf> {
        let (settings, password) = ServerSettings::from_form(values)?;
        settings.create(&password)
    }

    /// The creation form, holding the server's connection string and password.
    fn edit_form(&self, path: &Path) -> anyhow::Result<Form> {
        let settings = ServerSettings::load(path)?;
        Ok(server_form("Edit SQL Server", "Save", &settings.form_values(&settings::password(path))))
    }

    fn edit(&self, path: &Path, values: &FormValues) -> anyhow::Result<()> {
        let (settings, password) = ServerSettings::from_form(values)?;
        settings.save(path, &password)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use code_code_core::Ide;
    use code_code_core::ide::{BindingState, ThreadBinding, WorkspaceRequest};
    use code_code_core::plugin::view::FormValues;
    use code_code_core::plugin::{Plugins, Provisioning};
    use code_code_core::runtime::{self, Model};
    use code_code_core::workspace::Workspace;

    use super::{SESSION_CHOICE, ServerSettings, SqlPlugin};

    /// The form of a server at `host`.
    fn server_at(host: &str) -> FormValues {
        [("host", host), ("user", "app"), ("password", "pw")].map(|(id, value)| (id.to_string(), value.to_string())).into()
    }

    /// The chat thread `t1` of the server at `path`, with a session of its own.
    fn own_session(path: &Path) -> ThreadBinding {
        ThreadBinding {
            thread: "t1".into(),
            project: path.to_path_buf(),
            kind: "sql".into(),
            choice: SESSION_CHOICE.into(),
            provisioning: Provisioning::NewInstance,
            settings: None,
            label: None,
            cwd: path.to_path_buf(),
            checkout: None,
            state: BindingState::Ready,
            revision: 1,
        }
    }

    /// Whether the session of `workspace` is with the server at `host`.
    fn is_with(workspace: &Model<Workspace>, host: &str) -> bool {
        let workspace = workspace.read();
        workspace.project().and_then(|project| project.model().agent_brief()).is_some_and(|brief| brief.contains(&format!("server at {host}:")))
    }

    #[test]
    fn an_edited_server_is_the_one_its_chat_threads_work_on_from_then_on() {
        let dir = std::env::temp_dir().join(format!("code-code-sql-edit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (settings, password) = ServerSettings::from_form(&server_at("before.invalid")).unwrap();
        settings.save(&dir, &password).unwrap();
        let ide = Ide::in_memory(Plugins::new(vec![Box::new(SqlPlugin)], Vec::new()));
        let ix = ide.update(|ide| ide.open_project(dir.clone())).unwrap().index;
        let thread = own_session(ide.read().projects()[ix].path());
        let owner = ide.read().projects()[ix].reference();
        let shown = runtime::block_on(Ide::resolve_workspace(&ide, WorkspaceRequest::Bound { owner, binding: Box::new(thread.clone()) })).unwrap();
        ide.update(|ide| ide.present(&shown)).unwrap();
        let before = runtime::block_on(Ide::thread_workspace(&ide, thread.clone())).unwrap();
        assert!(is_with(&before, "before.invalid"));

        ide.update(|ide| ide.edit_local_project(ix, &server_at("after.invalid"))).unwrap();

        let original = ide.update(|ide| ide.loaded_workspace(ix)).unwrap();
        let after = runtime::block_on(Ide::thread_workspace(&ide, thread)).unwrap();
        assert!(is_with(&original, "after.invalid"));
        assert!(is_with(&after, "after.invalid"), "the thread kept its session with the server as it was");
        assert_ne!(original.read().id(), after.read().id());
        assert_eq!(ide.read().current().map(|shown| shown.id()), Some(after.read().id()), "the window left the thread's session");
        assert!(!ide.read().loaded_here().contains(&before));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
