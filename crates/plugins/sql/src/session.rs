//! The connections to an open server, on the SQL runtime: per database, one that runs the
//! user's queries and one that reads what the database holds and applies edits, so the
//! tree and autocomplete answer while a long query runs. What was read of a database's
//! objects and columns is kept until the tree is refreshed.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::Result;
use crate::drivers::schema::{ColumnInfo, ObjectName, SchemaObject};
use crate::drivers::{Canceller, Connection, Dialect, ServerConfig, connect, runtime};
use futures::future::BoxFuture;

/// A connection, held while it is used.
type Shared = Arc<tokio::sync::Mutex<Held>>;

/// A connection, and whether to make sure it still works before it is used again.
struct Held {
    connection: Box<dyn Connection>,
    /// Its last use failed or never finished, which may have left it broken.
    suspect: bool,
}

/// What was read of the databases, by what it is of.
type Cache<K, T> = Mutex<HashMap<K, Arc<Vec<T>>>>;

/// What a connection is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Use {
    /// The user's queries, which may run long and be cancelled.
    Query,
    /// Reading what the database holds, and applying edits.
    Catalog,
}

/// An open server's connections.
pub(crate) struct Session {
    config: ServerConfig,
    password: String,
    /// The database a connection opens when none is asked for, once known.
    default_database: OnceLock<String>,
    connections: Mutex<HashMap<(String, Use), Shared>>,
    objects: Cache<String, SchemaObject>,
    columns: Cache<(String, ObjectName), ColumnInfo>,
    /// What stops the query that runs.
    running: Mutex<Option<Canceller>>,
}

impl Session {
    pub(crate) fn new(config: ServerConfig, password: String) -> Arc<Self> {
        let default_database = OnceLock::new();
        if let Some(database) = &config.database {
            let _ = default_database.set(database.clone());
        }
        Arc::new(Self {
            config,
            password,
            default_database,
            connections: Mutex::default(),
            objects: Mutex::default(),
            columns: Mutex::default(),
            running: Mutex::default(),
        })
    }

    pub(crate) fn dialect(&self) -> Dialect {
        self.config.engine.dialect()
    }

    /// The database a connection opens when none is asked for, once known.
    pub(crate) fn default_database(&self) -> Option<String> {
        self.default_database.get().cloned()
    }

    /// Do `work` with the connection for `purpose` to `database` (the default one for
    /// `None`), on the SQL runtime.
    pub(crate) async fn with<T: Send + 'static>(
        self: &Arc<Self>,
        database: Option<String>,
        purpose: Use,
        work: impl for<'c> FnOnce(&'c mut Box<dyn Connection>) -> BoxFuture<'c, Result<T>> + Send + 'static,
    ) -> Result<T> {
        let session = self.clone();
        runtime::run(async move {
            let mut held = session.usable(database, purpose).await?;
            let result = work(&mut held.connection).await;
            held.suspect = result.is_err();
            result
        })
        .await
    }

    /// Run `script` in `database` with the query connection, which [`Self::cancel`] stops.
    pub(crate) async fn run(self: &Arc<Self>, database: Option<String>, script: String, max_rows: usize) -> Result<crate::drivers::results::RunReport> {
        let session = self.clone();
        runtime::run(async move {
            let mut held = session.usable(database, Use::Query).await?;
            *session.running.lock().expect("running") = Some(held.connection.canceller());
            let report = held.connection.run(&script, max_rows).await;
            *session.running.lock().expect("running") = None;
            held.suspect = report.error.is_some();
            Ok(report)
        })
        .await
    }

    /// Stop the query that runs, if one does.
    pub(crate) async fn cancel(&self) -> Result<()> {
        let canceller = self.running.lock().expect("running").clone();
        match canceller {
            Some(canceller) => runtime::run(async move { canceller.cancel().await }).await,
            None => Ok(()),
        }
    }

    /// The tables, views, procedures and functions of `database`, read once.
    pub(crate) async fn objects(self: &Arc<Self>, database: &str) -> Result<Arc<Vec<SchemaObject>>> {
        if let Some(objects) = self.objects.lock().expect("objects").get(database) {
            return Ok(objects.clone());
        }
        let objects = Arc::new(self.with(Some(database.to_string()), Use::Catalog, |connection| connection.objects()).await?);
        self.objects.lock().expect("objects").insert(database.to_string(), objects.clone());
        Ok(objects)
    }

    /// The columns of `object` in `database`, read once.
    pub(crate) async fn columns(self: &Arc<Self>, database: &str, object: &ObjectName) -> Result<Arc<Vec<ColumnInfo>>> {
        let key = (database.to_string(), object.clone());
        if let Some(columns) = self.columns.lock().expect("columns").get(&key) {
            return Ok(columns.clone());
        }
        let name = object.clone();
        let columns = self.with(Some(database.to_string()), Use::Catalog, move |connection| Box::pin(async move { connection.columns(&name).await })).await?;
        let columns = Arc::new(columns);
        self.columns.lock().expect("columns").insert(key, columns.clone());
        Ok(columns)
    }

    /// Forget what was read of `database` (of every database for `None`), to read it again.
    pub(crate) fn forget(&self, database: Option<&str>) {
        let mut objects = self.objects.lock().expect("objects");
        let mut columns = self.columns.lock().expect("columns");
        match database {
            Some(database) => {
                objects.remove(database);
                columns.retain(|(of, _), _| of != database);
            }
            None => {
                objects.clear();
                columns.clear();
            }
        }
    }

    /// Forget the columns of `object` in `database`, which changed.
    pub(crate) fn forget_columns(&self, database: &str, object: &ObjectName) {
        self.columns.lock().expect("columns").remove(&(database.to_string(), object.clone()));
    }

    /// The connection for `purpose` to `database`, held for a use: opened again first
    /// when its last use left it broken, so a dropped or cancelled connection mends itself.
    async fn usable(&self, database: Option<String>, purpose: Use) -> Result<tokio::sync::OwnedMutexGuard<Held>> {
        let shared = self.connection(database, purpose).await?;
        let mut held = shared.lock_owned().await;
        if held.suspect && held.connection.ping().await.is_err() {
            let database = held.connection.database().to_string();
            held.connection = connect(&self.config, &self.password, Some(&database)).await?;
        }
        held.suspect = true;
        Ok(held)
    }

    /// The connection for `purpose` to `database`, opened the first time.
    async fn connection(&self, database: Option<String>, purpose: Use) -> Result<Shared> {
        let database = database.or_else(|| self.default_database());
        if let Some(database) = &database
            && let Some(connection) = self.connections.lock().expect("connections").get(&(database.clone(), purpose))
        {
            return Ok(connection.clone());
        }
        let connection = connect(&self.config, &self.password, database.as_deref()).await?;
        let name = connection.database().to_string();
        let _ = self.default_database.set(name.clone());
        let shared: Shared = Arc::new(tokio::sync::Mutex::new(Held { connection, suspect: false }));
        let mut connections = self.connections.lock().expect("connections");
        Ok(connections.entry((name, purpose)).or_insert(shared).clone())
    }
}

/// Connect to the server `config` describes and say what was found.
pub(crate) async fn try_server(config: ServerConfig, password: String) -> Result<String> {
    runtime::run(async move {
        let mut connection = connect(&config, &password, None).await?;
        let databases = connection.databases().await?;
        let version = connection.server_version().split(',').next().unwrap_or_default().to_string();
        Ok(format!("Connected to {version} · {} databases", databases.len()))
    })
    .await
}
