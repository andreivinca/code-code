//! What it takes to reach a SQL server: its engine, where it listens, how to sign in and
//! how the connection is protected. The password is not part of it: it is kept apart and
//! handed to [`connect`](crate::drivers::connect) when connecting.

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};

use crate::drivers::dialect::Dialect;

/// The kind of SQL server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Engine {
    #[default]
    Postgres,
    SqlServer,
}

impl Engine {
    /// Every engine, in the order a form offers them.
    pub const ALL: [Self; 2] = [Self::Postgres, Self::SqlServer];

    /// What a form and the settings call it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Postgres => "postgres",
            Self::SqlServer => "sql_server",
        }
    }

    /// The engine a form calls `id`.
    pub fn of_id(id: &str) -> Result<Self> {
        Self::ALL.into_iter().find(|engine| engine.id() == id).with_context(|| format!("{id} is not a server type (have: {})", Self::ALL.map(Self::id).join(", ")))
    }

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

impl Encryption {
    /// Every one, in the order a form offers them.
    pub const ALL: [Self; 3] = [Self::Preferred, Self::Required, Self::Off];

    /// What a form and the settings call it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Preferred => "preferred",
            Self::Required => "required",
        }
    }

    /// What people call it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Preferred => "When the server offers it",
            Self::Required => "Required",
        }
    }

    /// The one a form calls `id`.
    pub fn of_id(id: &str) -> Result<Self> {
        Self::ALL.into_iter().find(|encryption| encryption.id() == id).with_context(|| format!("{id} is not an encryption (have: {})", Self::ALL.map(Self::id).join(", ")))
    }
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
