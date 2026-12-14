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

use code_code_core::plugin::view::{FieldKind, Form, FormField, FormValues, PluginFuture};
use code_code_core::plugin::{ProjectModel, ProjectPlugin, ToolInstall};

pub use model::SqlServer;
use drivers::Engine;
use settings::{SETTINGS_FILE, ServerSettings};

/// A database: a cylinder.
const ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><ellipse cx="12" cy="5" rx="8" ry="3"/><path d="M4 5v14c0 1.66 3.58 3 8 3s8-1.34 8-3V5"/><path d="M4 12c0 1.66 3.58 3 8 3s8-1.34 8-3"/></svg>"##;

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

    /// The drivers are part of code-code.
    fn missing_tools(&self) -> Option<ToolInstall> {
        None
    }

    fn creation_form(&self) -> Option<Form> {
        Some(server_form("Add SQL Server", "Add", &FormValues::new()))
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

/// The form of a server, titled `title`, its button `submit`, its fields holding `values`
/// (else their defaults).
fn server_form(title: &str, submit: &str, values: &FormValues) -> Form {
    let engines = vec![("postgres".to_string(), Engine::Postgres.label().to_string()), ("sql_server".to_string(), Engine::SqlServer.label().to_string())];
    let encryptions = vec![
        ("preferred".to_string(), "When the server offers it".to_string()),
        ("required".to_string(), "Required".to_string()),
        ("off".to_string(), "Off".to_string()),
    ];
    let mut fields = vec![
        FormField::new("engine", "Server type", FieldKind::Dropdown(engines)).value("postgres"),
        FormField::new("name", "Name", FieldKind::Text).placeholder("host:port"),
        FormField::new("connection_string", "Connection string", FieldKind::Text).placeholder("postgres://user:password@host/database or Server=host;User Id=..."),
        FormField::new("host", "Host", FieldKind::Text).placeholder("localhost").advanced(),
        FormField::new("port", "Port", FieldKind::Number).placeholder("5432 or 1433").advanced(),
        FormField::new("user", "User", FieldKind::Text).advanced(),
        FormField::new("password", "Password", FieldKind::Password).advanced(),
        FormField::new("database", "Database", FieldKind::Text).placeholder("the server's default").advanced(),
        FormField::new("encryption", "Encryption", FieldKind::Choice(encryptions)).value("preferred").advanced(),
        FormField::new("trust_certificate", "Trust the server's certificate", FieldKind::Checkbox).value("false").advanced(),
    ];
    for field in &mut fields {
        if let Some(value) = values.get(&field.id) {
            field.value = value.clone();
        }
    }
    Form { title: title.into(), fields, submit: submit.into(), test: Some("Test Connection".into()) }
}
