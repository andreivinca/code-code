//! Debugging through a debug adapter, which speaks the Debug Adapter Protocol
//! (DAP): the wire format, the client that talks to the adapter, the parts of
//! its messages the IDE reads, and the breakpoints the user sets. Which adapter
//! a project uses is up to its plugin.

mod adapter;
mod breakpoints;
mod client;
mod inspect;
mod types;

pub use adapter::{AdapterServer, AdapterSession, free_port, start_adapter};
pub use breakpoints::{Breakpoints, LineEdit};
pub use client::{DapClient, DapMessage};
pub use inspect::{Inspected, evaluate, evaluate_variable, frame_variables, inspect_variables, variables};
pub use types::{StackFrame, Stopped, Thread, Variable};
