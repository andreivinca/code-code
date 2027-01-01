//! The .NET SDK as the user installed it: the `dotnet` CLI, which builds and runs
//! the projects and installs the language server.

use std::path::PathBuf;
use std::process::Command;

use code_code_core::paths::{find_program, program_name};
use code_code_core::process;

/// The CLI, as a shell finds it.
pub const DOTNET: &str = "dotnet";

/// The environment variable that keeps the CLI from sending telemetry, and its value.
pub const TELEMETRY_OPTOUT: (&str, &str) = ("DOTNET_CLI_TELEMETRY_OPTOUT", "1");

/// What `dotnet test` finds in its environment: the language its output is read in, too.
pub const TEST_ENV: [(&str, &str); 2] = [TELEMETRY_OPTOUT, ("DOTNET_CLI_UI_LANGUAGE", "en")];

/// The CLI on the `PATH`, when the .NET SDK is installed.
pub fn find_dotnet() -> Option<PathBuf> {
    find_program(DOTNET)
}

/// The CLI, to run without input, a console window or telemetry.
pub fn dotnet() -> Command {
    let mut command = process::command(program_name(DOTNET));
    command.env(TELEMETRY_OPTOUT.0, TELEMETRY_OPTOUT.1);
    command
}
