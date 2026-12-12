//! What the IDE knows about .NET: solutions and their projects, and the `dotnet`
//! command lines that build and run them.

mod commands;
mod launch;
mod launch_target;
mod parse;
mod project;
mod sln;
mod slnx;
mod types;

pub use commands::{RunTarget, build_command, run_command};
pub use launch::launch_files;
pub use launch_target::LaunchTarget;
pub use types::{RunProfile, SlnNode, Solution, SolutionFile};
