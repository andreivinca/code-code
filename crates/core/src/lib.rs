//! The code-code engine: projects, documents, build and run, debugging, terminals
//! and code intelligence, with no user interface. Frontends (the desktop window,
//! the MCP server, any later one) drive an [`Ide`] and show what it holds. What
//! is particular to a kind of project (a .NET solution) comes from its
//! [`plugin`].
//!
//! The engine runs on one thread: [`runtime`] holds its tasks, which the host
//! drives, and [`events`] tells frontends what changed.

pub mod agent_instructions;
pub mod artifacts;
pub mod chat;
pub mod core_seat;
pub mod debugger;
pub mod document;
pub mod events;
pub mod explorer;
pub mod framing;
pub mod fuzzy;
pub mod git;
pub mod handle;
mod hex;
pub mod ide;
pub mod identity;
pub mod install;
pub mod kept_chats;
pub mod language_server;
pub mod machine_name;
pub mod paths;
pub mod phone_notifications;
pub mod plugin;
pub mod process;
pub mod project;
pub mod project_memory;
pub mod runtime;
pub mod search;
pub mod sent_files;
pub mod state;
pub mod terminal;
mod test_queue;
#[cfg(any(test, feature = "fixture"))]
pub mod testing;
pub mod update;
pub mod workspace;

pub use ide::Ide;
