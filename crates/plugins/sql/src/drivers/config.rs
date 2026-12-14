//! What it takes to reach a SQL server: its engine, where it listens, how to sign in and
//! how the connection is protected. The password is not part of it: it is kept apart and
//! handed to [`connect`](crate::drivers::connect) when connecting.

use serde::{Deserialize, Serialize};

use crate::drivers::dialect::Dialect;

/// The kind of SQL server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Engine {
    Postgres,
    SqlServer,
}

impl Engine {
    /// The port the engine listens on unless told otherwise.
    pub fn default_port(self) -> u16 {
        match self {
            Engine::Postgres => 5432,
            Engine::SqlServer => 1433,
        }
    }

    /// What people call the engine.
    pub fn label(self) -> &'static str {
        match self {
            Engine::Postgres => "PostgreSQL",
            Engine::SqlServer => "Microsoft SQL Server",
        }
    }

    /// How the engine's SQL quotes names and writes values.
    pub fn dialect(self) -> Dialect {
        match self {
            Engine::Postgres => Dialect::Postgres,
            Engine::SqlServer => Dialect::SqlServer,
        }
    }
}

/// How the connection signs in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum Auth {
    /// A user of the server and its password.
    Password { user: String },
}

/// Whether the connection is encrypted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Encryption {
    /// Never encrypted.
    Off,
    /// Encrypted when the server offers it.
    #[default]
    Preferred,
    /// Encrypted, or no connection.
    Required,
}

/// A SQL server: everything needed to connect to it but its password.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerConfig {
    pub engine: Engine,
    pub host: String,
    pub port: u16,
    pub auth: Auth,
    /// The database a connection opens when none is asked for; the server's default when
    /// `None` (`postgres` for PostgreSQL, the login's default database for SQL Server).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database: Option<String>,
    #[serde(default)]
    pub encryption: Encryption,
    /// Accept the server's certificate without checking who signed it (a self-signed one).
    #[serde(default)]
    pub trust_certificate: bool,
}

impl ServerConfig {
    /// The user the connection signs in as.
    pub fn user(&self) -> &str {
        match &self.auth {
            Auth::Password { user } => user,
        }
    }
}
