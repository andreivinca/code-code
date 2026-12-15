//! Code intelligence over the Language Server Protocol: the wire client, and the
//! language server of one project, which the project's plugin chooses. No UI.

mod client;
mod diagnostics;
mod positions;
mod progress;
mod refactoring;
mod server;
mod symbols;

pub use client::Notification;
pub use diagnostics::{Diagnostics, FileDiagnostics, PUBLISH_DIAGNOSTICS};
pub use progress::{Work, WorkInProgress};
pub use positions::{byte_offset, char_column, path_from_uri, uri_from_path, utf16_column};
pub use server::{LanguageServer, LanguageServerSpec};
