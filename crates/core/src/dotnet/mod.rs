//! What the IDE knows about .NET: solutions and their projects, the `dotnet`
//! command lines that build and run them, and the diagnostics MSBuild prints.

mod commands;
mod debug_launch;
mod diagnostics;
mod launch;
mod parse;
mod project;
mod sln;
mod slnx;
mod solution;

pub use commands::{RunTarget, build_command, run_command};
pub use debug_launch::DebugLaunch;
pub use diagnostics::{Diagnostic, parse_diagnostic};
pub use launch::launch_files;
pub use solution::{RunProfile, SlnNode, Solution};
