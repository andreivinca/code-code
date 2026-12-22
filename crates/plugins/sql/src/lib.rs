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

pub use model::SqlServer;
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
        Ok(Box::new(SqlServer::open(path)?))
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
