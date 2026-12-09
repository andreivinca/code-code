//! C# code intelligence from Microsoft's Roslyn language server, over the
//! Language Server Protocol: the wire client, installing the server, and the
//! server of one solution. No UI.

mod client;
mod install;
mod positions;
mod roslyn;

pub use client::Notification;
pub use install::{ensure_roslyn, find_roslyn};
pub use positions::{char_column, path_from_uri, utf16_column};
pub use roslyn::{PROJECTS_LOADED, RoslynServer};
