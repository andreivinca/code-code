//! Debugging .NET programs through netcoredbg, which speaks the Debug Adapter
//! Protocol (DAP): the wire format, the client that talks to the adapter, the
//! parts of its messages the IDE reads, and the breakpoints the user sets.

mod adapter;
mod breakpoints;
mod client;
mod inspect;
mod install;
mod types;

pub use adapter::{ensure_netcoredbg, find_netcoredbg};
pub use breakpoints::{Breakpoints, LineEdit};
pub use client::{DapClient, DapEvent};
pub use inspect::{Inspected, evaluate, evaluate_variable, frame_variables, inspect_variables, variables};
pub use types::{StackFrame, Stopped, Thread, Variable};
