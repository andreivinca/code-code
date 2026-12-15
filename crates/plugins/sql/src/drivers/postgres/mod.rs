//! PostgreSQL, through tokio-postgres: a connection is one database, statements run one
//! by one through the extended protocol (so each result knows its columns' types), and
//! the server's notices are kept for the run's messages.

mod schema;
mod values;

use std::time::{Duration, Instant};

use anyhow::Result;
use futures::future::BoxFuture;
use futures::{StreamExt, TryStreamExt};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio_postgres::config::SslMode;
use tokio_postgres::types::ToSql;
use tokio_postgres::{AsyncMessage, Client};
use tokio_postgres_rustls::MakeRustlsConnect;

use crate::drivers::config::{Encryption, ServerConfig};
use crate::drivers::connection::{Canceller, Connection, not_one_row};
use crate::drivers::dialect::Dialect;
use crate::drivers::results::{Column, Outcome, ResultSet, RunError, RunReport};
use crate::drivers::schema::{ColumnInfo, IndexInfo, ObjectKind, ObjectName, SchemaObject};
use crate::drivers::script;
use crate::drivers::tls;
use values::Cell;

/// The database a connection opens when neither it nor the server's settings name one.
const DEFAULT_DATABASE: &str = "postgres";

/// How long connecting may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// A statement without parameters.
const NO_PARAMETERS: [&(dyn ToSql + Sync); 0] = [];

pub(crate) struct PgConnection {
    client: Client,
    /// The notices the server sent, which the connection's task passes on.
    notices: UnboundedReceiver<String>,
    version: String,
    database: String,
    canceller: Canceller,
}

impl PgConnection {
    pub(crate) async fn connect(config: &ServerConfig, password: &str, database: Option<&str>) -> Result<Self> {
        let mut pg = tokio_postgres::Config::new();
        pg.host(&config.host)
            .port(config.port)
            .user(config.user())
            .password(password)
            .dbname(database.unwrap_or(DEFAULT_DATABASE))
            .application_name("code-code")
            .connect_timeout(CONNECT_TIMEOUT)
            .ssl_mode(match config.encryption {
                Encryption::Off => SslMode::Disable,
                Encryption::Preferred => SslMode::Prefer,
                Encryption::Required => SslMode::Require,
            });
        let tls = MakeRustlsConnect::new(tls::client_config(config.trust_certificate));
        let (client, mut connection) = pg.connect(tls.clone()).await?;
        let (sender, notices) = unbounded_channel();
        tokio::spawn(async move {
            let mut messages = futures::stream::poll_fn(move |cx| connection.poll_message(cx));
            while let Some(Ok(message)) = messages.next().await {
                if let AsyncMessage::Notice(notice) = message {
                    let _ = sender.send(format!("{}: {}", notice.severity(), notice.message()));
                }
            }
        });
        let row = client.query_one("SELECT version(), current_database()::text", &[]).await?;
        let token = client.cancel_token();
        let canceller = Canceller::new(move || {
            let token = token.clone();
            let tls = tls.clone();
            Box::pin(async move {
                token.cancel_query(tls).await?;
                Ok(())
            })
        });
        Ok(Self { version: row.get(0), database: row.get(1), client, notices, canceller })
    }

    async fn run_statement(&self, sql: &str, max_rows: usize) -> Result<Outcome, tokio_postgres::Error> {
        let statement = self.client.prepare(sql).await?;
        if statement.columns().is_empty() {
            let rows = self.client.execute_raw(&statement, NO_PARAMETERS).await?;
            return Ok(Outcome::Done { rows_affected: Some(rows) });
        }
        let columns = statement.columns().iter().map(|column| Column { name: column.name().to_string(), type_name: column.type_().name().to_string() }).collect();
        let mut set = ResultSet { columns, ..ResultSet::default() };
        let rows = self.client.query_raw(&statement, NO_PARAMETERS).await?;
        futures::pin_mut!(rows);
        while let Some(row) = rows.try_next().await? {
            if set.rows.len() == max_rows {
                set.truncated = true;
                break;
            }
            let cells = (0..row.len()).map(|index| row.try_get::<_, Cell>(index).map(|cell| cell.0)).collect::<Result<Vec<_>, _>>()?;
            set.rows.push(cells);
        }
        Ok(Outcome::Rows(set))
    }
}

impl Connection for PgConnection {
    fn server_version(&self) -> &str {
        &self.version
    }

    fn database(&self) -> &str {
        &self.database
    }

    fn databases(&mut self) -> BoxFuture<'_, Result<Vec<String>>> {
        Box::pin(schema::databases(&self.client))
    }

    fn objects(&mut self) -> BoxFuture<'_, Result<Vec<SchemaObject>>> {
        Box::pin(schema::objects(&self.client))
    }

    fn columns<'a>(&'a mut self, object: &'a ObjectName) -> BoxFuture<'a, Result<Vec<ColumnInfo>>> {
        Box::pin(schema::columns(&self.client, object))
    }

    fn indexes<'a>(&'a mut self, table: &'a ObjectName) -> BoxFuture<'a, Result<Vec<IndexInfo>>> {
        Box::pin(schema::indexes(&self.client, table))
    }

    fn run<'a>(&'a mut self, sql: &'a str, max_rows: usize) -> BoxFuture<'a, RunReport> {
        Box::pin(async move {
            let started = Instant::now();
            let mut report = RunReport::default();
            for (index, range) in script::units(sql, Dialect::Postgres).into_iter().enumerate() {
                match self.run_statement(&sql[range], max_rows).await {
                    Ok(outcome) => report.outcomes.push(outcome),
                    Err(error) => {
                        report.error = Some(RunError { message: describe(&error), statement: index });
                        break;
                    }
                }
            }
            while let Ok(notice) = self.notices.try_recv() {
                report.messages.push(notice);
            }
            report.elapsed = started.elapsed();
            report
        })
    }

    fn definition<'a>(&'a mut self, object: &'a ObjectName, kind: ObjectKind) -> BoxFuture<'a, Result<String>> {
        Box::pin(schema::definition(&self.client, object, kind))
    }

    fn apply<'a>(&'a mut self, statements: &'a [String], one_row_each: bool) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let transaction = self.client.transaction().await?;
            for statement in statements {
                let rows = transaction.execute(statement.as_str(), &[]).await.map_err(|error| anyhow::anyhow!(describe(&error)))?;
                if one_row_each && rows != 1 {
                    return Err(not_one_row(statement, rows));
                }
            }
            transaction.commit().await?;
            Ok(())
        })
    }

    fn canceller(&self) -> Canceller {
        self.canceller.clone()
    }

    fn ping(&mut self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            self.client.simple_query("SELECT 1").await?;
            Ok(())
        })
    }
}

/// The server's words for an error, with its detail, hint and where in the statement it is.
fn describe(error: &tokio_postgres::Error) -> String {
    let Some(db) = error.as_db_error() else {
        return error.to_string();
    };
    let mut text = format!("{}: {}", db.severity(), db.message());
    if let Some(detail) = db.detail() {
        text.push_str(&format!("\nDetail: {detail}"));
    }
    if let Some(hint) = db.hint() {
        text.push_str(&format!("\nHint: {hint}"));
    }
    if let Some(tokio_postgres::error::ErrorPosition::Original(position)) = db.position() {
        text.push_str(&format!("\nPosition: {position}"));
    }
    text
}
