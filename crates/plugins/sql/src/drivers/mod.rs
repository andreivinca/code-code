//! SQL servers, as code-code's frontends use them: a connection to a PostgreSQL or a
//! Microsoft SQL Server ([`connect`]), on a tokio runtime of its own ([`runtime`]), what
//! its databases hold ([`schema`]), running scripts and reading their results
//! ([`results`], [`values`]), splitting a script into what runs at once ([`script`]), and
//! the statements that apply edits of a table's rows ([`edit`]). No user interface and no
//! engine: the engine and the frontends build on it.

pub mod config;
pub mod connection;
pub mod connection_string;
pub mod dialect;
pub mod edit;
pub mod results;
pub mod runtime;
pub mod schema;
pub mod script;
pub mod values;

mod postgres;
mod sqlserver;
mod tls;

#[cfg(test)]
mod tests;

pub use config::{Auth, Encryption, Engine, ServerConfig};
pub use connection::{Canceller, Connection, connect};
pub use connection_string::ConnectionString;
pub use dialect::Dialect;
