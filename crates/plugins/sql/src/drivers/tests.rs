//! Both drivers against real servers. They need one each, named by
//! `CODE_CODE_TEST_POSTGRES` and `CODE_CODE_TEST_SQLSERVER` as `host:port:user:password`, and
//! run with `cargo test -p code-code-sql-plugin -- --ignored`. Each works in a table of its own,
//! which it drops again.

use std::time::Duration;

use crate::drivers::edit::{self, RowChange};
use crate::drivers::results::Outcome;
use crate::drivers::schema::{ObjectKind, ObjectName};
use crate::drivers::values::Value;
use crate::drivers::{Auth, Connection, Dialect, Encryption, Engine, ServerConfig, connect, runtime};

/// The server named by `variable`, and its password.
fn server(variable: &str, engine: Engine) -> (ServerConfig, String) {
    let value = std::env::var(variable).unwrap_or_else(|_| panic!("{variable} names no server (host:port:user:password)"));
    let mut parts = value.splitn(4, ':');
    let mut next = || parts.next().unwrap_or_else(|| panic!("{variable} is host:port:user:password")).to_string();
    let host = next();
    let port = next().parse().expect("a port number");
    let user = next();
    let password = next();
    let config = ServerConfig { engine, host, port, auth: Auth::Password { user }, database: None, encryption: Encryption::Preferred, trust_certificate: true };
    (config, password)
}

fn rows(outcome: &Outcome) -> &Vec<Vec<Value>> {
    match outcome {
        Outcome::Rows(set) => &set.rows,
        Outcome::Done { .. } => panic!("expected rows, got {outcome:?}"),
    }
}

/// Create a table, read it back through a script, the catalog and an edit, then drop it.
async fn round_trip(mut connection: Box<dyn Connection>, dialect: Dialect, schema: &str, create: &str, insert: &str) {
    let table = ObjectName::new(schema, "code_code_test");
    let qualified = dialect.qualified(&table);
    let _ = connection.run(&format!("DROP TABLE {qualified}"), 10).await;

    let report = connection.run(&format!("{create};\n{insert};\nSELECT * FROM {qualified} ORDER BY id"), 10).await;
    assert_eq!(report.error, None);
    let last = report.outcomes.last().expect("the select's rows");
    assert_eq!(rows(last).len(), 2);
    assert_eq!(rows(last)[0][1], Value::Text("Northwind".into()));
    assert_eq!(rows(last)[1][2], Value::Null);

    let objects = connection.objects().await.unwrap();
    assert!(objects.iter().any(|object| object.name == table && object.kind == ObjectKind::Table));
    let columns = connection.columns(&table).await.unwrap();
    assert_eq!(columns.iter().map(|column| column.name.as_str()).collect::<Vec<_>>(), ["id", "name", "limit_amount"]);
    assert_eq!(columns[0].primary_key, Some(1));
    assert!(columns[2].nullable);
    let indexes = connection.indexes(&table).await.unwrap();
    assert!(indexes.iter().any(|index| index.primary_key && index.columns == ["id"]));

    let change = RowChange::Update { key: vec![("id".into(), Some("2".into()))], set: vec![("limit_amount".into(), Some("10.50".into()))] };
    connection.apply(&edit::statements(dialect, &table, &[change]).unwrap(), true).await.unwrap();
    let missing = RowChange::Delete { key: vec![("id".into(), Some("99".into()))] };
    assert!(connection.apply(&edit::statements(dialect, &table, &[missing]).unwrap(), true).await.is_err());

    let report = connection.run(&format!("SELECT limit_amount FROM {qualified} WHERE id = 2"), 10).await;
    assert_eq!(rows(&report.outcomes[0])[0][0], Value::Decimal("10.50".into()));

    let next_unit = match dialect {
        Dialect::Postgres => ";\n",
        Dialect::SqlServer => "\nGO\n",
    };
    let report = connection.run(&format!("SELECT * FROM {qualified}{next_unit}SELECT nonsense FROM {qualified}"), 1).await;
    assert!(matches!(&report.outcomes[0], Outcome::Rows(set) if set.truncated && set.rows.len() == 1));
    assert_eq!(report.error.map(|error| error.statement), Some(1));

    connection.run(&format!("DROP TABLE {qualified}"), 10).await;
}

/// Start a long statement, cancel it, and see the run end with an error.
async fn cancel(mut connection: Box<dyn Connection>, sleep: &str) {
    let canceller = connection.canceller();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        canceller.cancel().await.unwrap();
    });
    let report = tokio::time::timeout(Duration::from_secs(10), connection.run(sleep, 10)).await.expect("the cancel stops the statement");
    assert!(report.error.is_some());
}

#[test]
#[ignore = "needs a PostgreSQL server: CODE_CODE_TEST_POSTGRES"]
fn postgres_round_trip() {
    let (config, password) = server("CODE_CODE_TEST_POSTGRES", Engine::Postgres);
    smol::block_on(runtime::run(async move {
        let connection = connect(&config, &password, None).await?;
        assert!(connection.server_version().starts_with("PostgreSQL"));
        round_trip(
            connection,
            config.engine.dialect(),
            "public",
            "CREATE TABLE public.code_code_test (id int PRIMARY KEY, name text NOT NULL, limit_amount numeric(12,2))",
            "INSERT INTO public.code_code_test VALUES (1, 'Northwind', 5), (2, 'Contoso', NULL)",
        )
        .await;
        cancel(connect(&config, &password, None).await?, "SELECT pg_sleep(30)").await;
        Ok(())
    }))
    .unwrap();
}

#[test]
#[ignore = "needs a SQL Server: CODE_CODE_TEST_SQLSERVER"]
fn sql_server_round_trip() {
    let (config, password) = server("CODE_CODE_TEST_SQLSERVER", Engine::SqlServer);
    smol::block_on(runtime::run(async move {
        let connection = connect(&config, &password, None).await?;
        assert!(connection.server_version().starts_with("Microsoft SQL Server"));
        round_trip(
            connection,
            config.engine.dialect(),
            "dbo",
            "CREATE TABLE dbo.code_code_test (id int PRIMARY KEY, name nvarchar(200) NOT NULL, limit_amount decimal(12,2))",
            "INSERT INTO dbo.code_code_test VALUES (1, N'Northwind', 5), (2, N'Contoso', NULL)",
        )
        .await;
        cancel(connect(&config, &password, None).await?, "WAITFOR DELAY '00:00:30'").await;
        Ok(())
    }))
    .unwrap();
}

/// The driver stops a statement after 30 seconds unless told otherwise.
#[test]
#[ignore = "needs a SQL Server: CODE_CODE_TEST_SQLSERVER"]
fn sql_server_lets_a_long_statement_finish() {
    let (config, password) = server("CODE_CODE_TEST_SQLSERVER", Engine::SqlServer);
    smol::block_on(runtime::run(async move {
        let mut connection = connect(&config, &password, None).await?;
        let report = connection.run("WAITFOR DELAY '00:00:32'; SELECT 1", 10).await;
        assert_eq!(report.error, None);
        Ok(())
    }))
    .unwrap();
}
