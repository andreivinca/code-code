//! An open SQL server: no files, but the tree of its databases in the right panel, queries
//! that run in one of them, and the views of its tables' rows and designs.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Result, bail};
use code_code_core::explorer::{Node, ROOT_ID};
use code_code_core::plugin::view::{Completion, Effect, Grid, ItemAction, PluginFuture, TextRunner, TreeItem, View};
use code_code_core::plugin::{DataModel, ProjectModel, Scan};
use crate::drivers::schema::ObjectKind;
use crate::drivers::{Auth, ServerConfig};

use crate::actions;
use crate::completion;
use crate::design;
use crate::editing;
use crate::results::{self, MAX_ROWS};
use crate::session::{Session, Use};
use crate::settings::{self, ServerSettings};
use crate::tree::{self, Item};
use crate::view_key::ViewKey;

pub struct SqlProject {
    /// The folder of its settings.
    path: PathBuf,
    name: String,
    /// What an agent of its chat is told of it.
    brief: String,
    session: Arc<Session>,
}

impl SqlProject {
    /// The server whose settings are in the folder `path`.
    pub fn open(path: &Path) -> Result<Self> {
        let settings = ServerSettings::load(path)?;
        let password = settings::password(path);
        Ok(Self { path: path.to_path_buf(), name: settings.name, brief: brief(&settings.config), session: Session::new(settings.config, password) })
    }
}

/// What an agent of the chat of the server `config` reaches is told of it.
fn brief(config: &ServerConfig) -> String {
    let Auth::Password { user } = &config.auth;
    let database = match &config.database {
        Some(database) => format!("`{database}`"),
        None => "the login's default database".to_string(),
    };
    format!(
        "It is a {} server at {}:{}, signed in as `{user}`. run_query runs SQL on it, in `context` (a database; \
         list_query_contexts lists them), else in {database}: PostgreSQL statement by statement, SQL Server batch by \
         batch (GO lines). get_tree lists its databases, their tables, views, procedures and functions, then a table's \
         columns, keys and indexes. Edit Top 200 Rows and Design open editable grids, whose changes apply as UPDATE, \
         INSERT and DELETE by primary key, or ALTER TABLE, in one transaction. For edit_project, a connection string wins \
         over host, port, user and database: to change those, give a new connection_string, or an empty one with the fields.",
        config.engine.label(),
        config.host,
        config.port
    )
}

impl ProjectModel for SqlProject {
    fn path(&self) -> &Path {
        &self.path
    }

    fn dir(&self) -> &Path {
        &self.path
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn noun(&self) -> &'static str {
        "SQL Server"
    }

    fn explorer_title(&self) -> &'static str {
        "Databases"
    }

    /// A server has no files to show.
    fn scanner(&self) -> Box<dyn FnOnce() -> Scan + Send> {
        let name = self.name.clone();
        Box::new(move || Scan { root: Node { id: ROOT_ID.to_string(), label: name, children: Vec::new() }, ignored: Vec::new(), ignored_files: Default::default() })
    }

    fn agent_brief(&self) -> Option<String> {
        Some(self.brief.clone())
    }

    fn has_terminals(&self) -> bool {
        false
    }

    fn data(&self) -> Option<&dyn DataModel> {
        Some(self)
    }
}

impl DataModel for SqlProject {
    fn tree_title(&self) -> &str {
        "Databases"
    }

    fn tree_children(&self, parent: Option<&str>) -> PluginFuture<Vec<TreeItem>> {
        let session = self.session.clone();
        let parent = parent.map(str::to_string);
        Box::pin(async move { tree::children(&session, parent.as_deref()).await })
    }

    fn item_actions(&self, item: &TreeItem) -> Vec<ItemAction> {
        Item::parse(&item.id).map(|item| actions::item_actions(&item)).unwrap_or_default()
    }

    fn run_item_action(&self, item: &TreeItem, action: &str) -> PluginFuture<Vec<Effect>> {
        let session = self.session.clone();
        let item = Item::parse(&item.id);
        let action = action.to_string();
        Box::pin(async move { actions::run(&session, item?, &action).await })
    }

    fn text_runner(&self) -> TextRunner {
        TextRunner { extension: "sql".into(), context_label: "Database".into() }
    }

    fn contexts(&self) -> PluginFuture<Vec<String>> {
        let session = self.session.clone();
        Box::pin(async move { session.with(None, Use::Catalog, |connection| connection.databases()).await })
    }

    fn default_context(&self) -> Option<String> {
        self.session.default_database()
    }

    fn run_text(&self, text: &str, context: Option<&str>, source: &str) -> PluginFuture<Vec<Effect>> {
        let session = self.session.clone();
        let (text, context, source) = (text.to_string(), context.map(str::to_string), source.to_string());
        Box::pin(async move {
            let report = session.run(context, text, MAX_ROWS).await?;
            let status = format!("{source}: {}", results::summary(&report));
            Ok(vec![Effect::Results(results::views(&report, &source)), Effect::Status(status)])
        })
    }

    fn cancel_run(&self) -> PluginFuture<()> {
        let session = self.session.clone();
        Box::pin(async move { session.cancel().await })
    }

    fn completions(&self, text: &str, offset: usize, context: Option<&str>) -> PluginFuture<Vec<Completion>> {
        let session = self.session.clone();
        let (text, context) = (text.to_string(), context.map(str::to_string));
        Box::pin(async move { completion::completions(&session, &text, offset, context).await })
    }

    fn describe_changes(&self, key: &str, grid: &Grid) -> Result<String> {
        let dialect = self.session.dialect();
        let statements = match ViewKey::parse(key)? {
            ViewKey::Data { object, .. } => editing::statements(dialect, &object, grid)?,
            ViewKey::Design { kind: ObjectKind::Table, object, .. } => design::statements(dialect, &object, grid)?,
            ViewKey::Design { .. } => bail!("A view's columns come from its query; change the query"),
        };
        match statements.is_empty() {
            true => Ok("No changes".to_string()),
            false => Ok(statements.iter().map(|statement| format!("{statement};")).collect::<Vec<_>>().join("\n")),
        }
    }

    fn apply_changes(&self, key: &str, grid: &Grid) -> PluginFuture<Vec<Effect>> {
        let session = self.session.clone();
        let (key, grid) = (ViewKey::parse(key), grid.clone());
        Box::pin(async move {
            let key = key?;
            let (count, view, refresh) = match &key {
                ViewKey::Data { database, object } => {
                    let count = editing::apply(&session, database, object, &grid).await?;
                    (count, editing::data_view(&session, database, object).await?, None)
                }
                ViewKey::Design { database, kind: ObjectKind::Table, object } => {
                    let count = design::apply(&session, database, object, &grid).await?;
                    let columns = Item::Columns { database: database.clone(), object: object.clone() }.id();
                    (count, design::design_view(&session, database, ObjectKind::Table, object).await?, Some(columns))
                }
                ViewKey::Design { .. } => bail!("A view's columns come from its query; change the query"),
            };
            let mut effects = vec![Effect::OpenView(view), Effect::Status(format!("{count} statements applied"))];
            effects.extend(refresh.map(|item| Effect::RefreshItem(Some(item))));
            Ok(effects)
        })
    }

    fn refresh_view(&self, key: &str) -> PluginFuture<Vec<Effect>> {
        let session = self.session.clone();
        let key = ViewKey::parse(key);
        Box::pin(async move { Ok(vec![Effect::OpenView(read_view(&session, &key?).await?)]) })
    }
}

/// The view `key` stands for, read again.
async fn read_view(session: &Arc<Session>, key: &ViewKey) -> Result<View> {
    match key {
        ViewKey::Data { database, object } => editing::data_view(session, database, object).await,
        ViewKey::Design { database, kind, object } => design::design_view(session, database, *kind, object).await,
    }
}
