//! Microsoft SQL Server, through tiberius-ng: a connection is one database, a script runs
//! batch by batch (the text between `GO` lines) and each batch answers all its sets of rows.

mod schema;
mod values;

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use futures::TryStreamExt;
use futures::future::BoxFuture;
use tiberius::error::Error as TdsError;
use tiberius::{AuthMethod, Client, Config, EncryptionLevel, QueryItem};
use tokio::net::TcpStream;
use tokio::sync::Notify;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

use crate::drivers::config::{Encryption, ServerConfig};
use crate::drivers::connection::{Canceller, Connection, not_one_row};
use crate::drivers::dialect::Dialect;
use crate::drivers::results::{Outcome, ResultSet, RunError, RunReport};
use crate::drivers::schema::{ColumnInfo, IndexInfo, ObjectKind, ObjectName, SchemaObject};
use crate::drivers::script;

/// How long connecting may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

type TdsClient = Client<Compat<TcpStream>>;

pub(crate) struct MsConnection {
    client: TdsClient,
    version: String,
    database: String,
    /// Notified to stop the batch that runs.
    cancel: Arc<Notify>,
}

impl MsConnection {
    pub(crate) async fn connect(config: &ServerConfig, password: &str, database: Option<&str>) -> Result<Self> {
        let mut tds = Config::new();
        tds.host(&config.host);
        tds.port(config.port);
        tds.authentication(AuthMethod::sql_server(config.user(), password));
        tds.application_name("code-code");
        // A statement runs until it is done or the user stops it; the driver's own limit is 30 seconds.
        tds.command_timeout(None);
        tds.encryption(match config.encryption {
            Encryption::Off => EncryptionLevel::Off,
            Encryption::Preferred => EncryptionLevel::On,
            Encryption::Required => EncryptionLevel::Required,
        });
        if config.trust_certificate {
            tds.trust_cert();
        }
        if let Some(database) = database {
            tds.database(database);
        }
        let mut client = tokio::time::timeout(CONNECT_TIMEOUT, open(tds)).await.map_err(|_| anyhow!("{}:{} did not answer in time", config.host, config.port))??;
        let row = client.simple_query("SELECT @@VERSION, DB_NAME()").await?.into_row().await?.context("the server did not say its version")?;
        let version = row.get::<&str, _>(0).unwrap_or_default().lines().next().unwrap_or_default().trim().to_string();
        let database = row.get::<&str, _>(1).unwrap_or_default().to_string();
        Ok(Self { client, version, database, cancel: Arc::new(Notify::new()) })
    }

    /// Run one batch, unless the canceller stops it first.
    async fn run_batch(&mut self, sql: &str, max_rows: usize) -> Result<Vec<Outcome>> {
        let cancel = self.cancel.clone();
        let finished = tokio::select! {
            outcomes = collect(&mut self.client, sql, max_rows) => Some(outcomes),
            _ = cancel.notified() => None,
        };
        match finished {
            Some(outcomes) => outcomes,
            None => {
                self.client.cancel_query().await?;
                bail!("The query was cancelled")
            }
        }
    }

    async fn apply_all(&mut self, statements: &[String], one_row_each: bool) -> Result<()> {
        for statement in statements {
            let result = self.client.execute(statement.as_str(), &[]).await.map_err(|error| anyhow!(describe(&error)))?;
            let rows = result.rows_affected().last().copied().unwrap_or(0);
            if one_row_each && rows != 1 {
                return Err(not_one_row(statement, rows));
            }
        }
        Ok(())
    }
}

/// Connect, following the server's redirection to another address (Azure SQL's gateway).
async fn open(mut tds: Config) -> Result<TdsClient> {
    let tcp = TcpStream::connect(tds.get_addr()).await?;
    tcp.set_nodelay(true)?;
    match Client::connect(tds.clone(), tcp.compat_write()).await {
        Ok(client) => Ok(client),
        Err(TdsError::Routing { host, port }) => {
            tds.host(&host);
            tds.port(port);
            let tcp = TcpStream::connect(tds.get_addr()).await?;
            tcp.set_nodelay(true)?;
            Ok(Client::connect(tds, tcp.compat_write()).await?)
        }
        Err(error) => Err(anyhow!(describe(&error))),
    }
}

/// Every set of rows a batch answers, each kept to `max_rows`.
async fn collect(client: &mut TdsClient, sql: &str, max_rows: usize) -> Result<Vec<Outcome>> {
    let mut stream = client.simple_query(sql).await.map_err(|error| anyhow!(describe(&error)))?;
    let mut outcomes = Vec::new();
    let mut current: Option<ResultSet> = None;
    while let Some(item) = stream.try_next().await.map_err(|error| anyhow!(describe(&error)))? {
        match item {
            QueryItem::Metadata(metadata) => {
                if let Some(set) = current.take() {
                    outcomes.push(Outcome::Rows(set));
                }
                let columns = metadata.columns().iter().map(values::column).collect();
                current = Some(ResultSet { columns, ..ResultSet::default() });
            }
            QueryItem::Row(row) => {
                if let Some(set) = current.as_mut() {
                    if set.rows.len() < max_rows {
                        set.rows.push(row.cells().map(|(_, data)| values::value(data)).collect());
                    } else {
                        set.truncated = true;
                    }
                }
            }
        }
    }
    if let Some(set) = current {
        outcomes.push(Outcome::Rows(set));
    }
    if outcomes.is_empty() {
        outcomes.push(Outcome::Done { rows_affected: None });
    }
    Ok(outcomes)
}

impl Connection for MsConnection {
    fn server_version(&self) -> &str {
        &self.version
    }

    fn database(&self) -> &str {
        &self.database
    }

    fn databases(&mut self) -> BoxFuture<'_, Result<Vec<String>>> {
        Box::pin(schema::databases(&mut self.client))
    }

    fn objects(&mut self) -> BoxFuture<'_, Result<Vec<SchemaObject>>> {
        Box::pin(schema::objects(&mut self.client))
    }

    fn columns<'a>(&'a mut self, object: &'a ObjectName) -> BoxFuture<'a, Result<Vec<ColumnInfo>>> {
        Box::pin(schema::columns(&mut self.client, object))
    }

    fn indexes<'a>(&'a mut self, table: &'a ObjectName) -> BoxFuture<'a, Result<Vec<IndexInfo>>> {
        Box::pin(schema::indexes(&mut self.client, table))
    }

    fn run<'a>(&'a mut self, sql: &'a str, max_rows: usize) -> BoxFuture<'a, RunReport> {
        Box::pin(async move {
            let started = Instant::now();
            let mut report = RunReport::default();
            for (index, range) in script::units(sql, Dialect::SqlServer).into_iter().enumerate() {
                match self.run_batch(&sql[range], max_rows).await {
                    Ok(mut outcomes) => report.outcomes.append(&mut outcomes),
                    Err(error) => {
                        report.error = Some(RunError { message: error.to_string(), statement: index });
                        break;
                    }
                }
            }
            report.elapsed = started.elapsed();
            report
        })
    }

    fn definition<'a>(&'a mut self, object: &'a ObjectName, _kind: ObjectKind) -> BoxFuture<'a, Result<String>> {
        Box::pin(schema::definition(&mut self.client, object))
    }

    fn apply<'a>(&'a mut self, statements: &'a [String], one_row_each: bool) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            self.client.begin_transaction().await?;
            match self.apply_all(statements, one_row_each).await {
                Ok(()) => {
                    self.client.commit_transaction().await?;
                    Ok(())
                }
                Err(error) => {
                    let _ = self.client.rollback_transaction().await;
                    Err(error)
                }
            }
        })
    }

    fn canceller(&self) -> Canceller {
        let cancel = self.cancel.clone();
        Canceller::new(move || {
            cancel.notify_waiters();
            Box::pin(async { Ok(()) })
        })
    }

    fn ping(&mut self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            self.client.simple_query("SELECT 1").await?.into_results().await?;
            Ok(())
        })
    }
}

/// The server's words for an error, with where it is, as SQL Server's tools show it.
fn describe(error: &TdsError) -> String {
    match error {
        TdsError::Server(token) => format!("Msg {}, Level {}, State {}, Line {}\n{}", token.code(), token.class(), token.state(), token.line(), token.message()),
        other => other.to_string(),
    }
}
