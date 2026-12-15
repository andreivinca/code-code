//! A connection to one database of a SQL server, the same for every engine: what the
//! database holds, running a script, cancelling it, applying edits of rows.

use std::sync::Arc;

use anyhow::Result;
use futures::future::BoxFuture;

use crate::drivers::config::{Engine, ServerConfig};
use crate::drivers::results::RunReport;
use crate::drivers::schema::{ColumnInfo, IndexInfo, ObjectKind, ObjectName, SchemaObject};
use crate::drivers::{postgres, sqlserver};

/// An open connection to one database. Its futures run on the SQL runtime
/// ([`runtime::run`](crate::drivers::runtime::run)).
pub trait Connection: Send {
    /// The server's product and version, as it reports them.
    fn server_version(&self) -> &str;

    /// The database the connection is in.
    fn database(&self) -> &str;

    /// The databases of the server the user may open.
    fn databases(&mut self) -> BoxFuture<'_, Result<Vec<String>>>;

    /// The database's tables, views, procedures and functions, without the server's own.
    fn objects(&mut self) -> BoxFuture<'_, Result<Vec<SchemaObject>>>;

    /// The columns of a table or view, in their order.
    fn columns<'a>(&'a mut self, object: &'a ObjectName) -> BoxFuture<'a, Result<Vec<ColumnInfo>>>;

    /// The indexes of a table.
    fn indexes<'a>(&'a mut self, table: &'a ObjectName) -> BoxFuture<'a, Result<Vec<IndexInfo>>>;

    /// Run `script`, keeping at most `max_rows` rows of each result. It runs unit by unit
    /// ([`script::units`](crate::drivers::script::units)) and stops at the first error.
    fn run<'a>(&'a mut self, script: &'a str, max_rows: usize) -> BoxFuture<'a, RunReport>;

    /// The source of a view, procedure or function (`CREATE ...`), as the server keeps it.
    fn definition<'a>(&'a mut self, object: &'a ObjectName, kind: ObjectKind) -> BoxFuture<'a, Result<String>>;

    /// Run `statements` in one transaction; any error rolls them all back, and so does a
    /// statement that changed no row or several when `one_row_each` is set (edits of rows).
    fn apply<'a>(&'a mut self, statements: &'a [String], one_row_each: bool) -> BoxFuture<'a, Result<()>>;

    /// What stops the script this connection runs, from elsewhere while it runs.
    fn canceller(&self) -> Canceller;

    /// Ask the server something trivial: an error says the connection can't be used
    /// any more (the server dropped it, or a cancelled request left it mid-message).
    fn ping(&mut self) -> BoxFuture<'_, Result<()>>;
}

/// Stops what a connection runs.
#[derive(Clone)]
pub struct Canceller(Arc<dyn Fn() -> BoxFuture<'static, Result<()>> + Send + Sync>);

impl Canceller {
    pub(crate) fn new(cancel: impl Fn() -> BoxFuture<'static, Result<()>> + Send + Sync + 'static) -> Self {
        Self(Arc::new(cancel))
    }

    /// Ask the server to stop the running statement; the run then ends with an error.
    pub async fn cancel(&self) -> Result<()> {
        (self.0)().await
    }
}

/// Connect to `database` of the server `config` describes (its default database when
/// `None`), signing in with `password`. Run it on the SQL runtime.
pub async fn connect(config: &ServerConfig, password: &str, database: Option<&str>) -> Result<Box<dyn Connection>> {
    let database = database.or(config.database.as_deref());
    match config.engine {
        Engine::Postgres => Ok(Box::new(postgres::PgConnection::connect(config, password, database).await?)),
        Engine::SqlServer => Ok(Box::new(sqlserver::MsConnection::connect(config, password, database).await?)),
    }
}

/// The error expected when one statement of [`Connection::apply`] changed `rows` rows.
pub(crate) fn not_one_row(statement: &str, rows: u64) -> anyhow::Error {
    anyhow::anyhow!("{statement} changed {rows} rows instead of one; nothing was applied")
}
