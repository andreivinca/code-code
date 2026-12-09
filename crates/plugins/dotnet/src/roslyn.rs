//! Finding Microsoft's Roslyn language server (the `roslyn-language-server` .NET
//! tool, the one behind the C# extension for VS Code), and installing it with
//! `dotnet tool install` into code-code's folder of the user's local app data.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

use anyhow::{Context as _, anyhow, bail, ensure};

/// What the server sends once the solution's projects have loaded.
pub const PROJECTS_LOADED: &str = "workspace/projectInitializationComplete";

/// The release to install. It is a prerelease: the tool has no other kind yet.
const VERSION: &str = "5.13.0-1.26514.10";

const PROGRAMS: &[&str] = if cfg!(windows) {
    &["roslyn-language-server.exe", "roslyn-language-server.cmd"]
} else {
    &["roslyn-language-server"]
};

const DOTNET: &str = if cfg!(windows) {
    "dotnet.exe"
} else {
    "dotnet"
};

/// The start-up check and a solution opening at the same time must not install it twice.
static INSTALLING: Mutex<()> = Mutex::new(());

/// The language server installed as a global tool (on the `PATH`), else where
/// code-code installed it.
pub fn find_roslyn() -> Option<PathBuf> {
    PROGRAMS.iter().find_map(|program| code_code_core::paths::find_on_path(program)).or_else(installed_program)
}

/// The language server, installed first when it is nowhere to be found. Blocks
/// while it installs, so call it off the UI thread.
pub fn ensure_roslyn() -> anyhow::Result<PathBuf> {
    match find_roslyn() {
        Some(program) => Ok(program),
        None => install(),
    }
}

/// Whether the .NET SDK, which installs and runs the language server, is on the `PATH`.
fn has_dotnet() -> bool {
    code_code_core::paths::find_on_path(DOTNET).is_some()
}

fn install() -> anyhow::Result<PathBuf> {
    let _installing = INSTALLING.lock().unwrap_or_else(|e| e.into_inner());
    let dir = install_dir().ok_or_else(|| anyhow!("There is no local app data folder to install the C# language server to"))?;
    if let Some(program) = program_in(&dir) {
        return Ok(program);
    }
    ensure!(has_dotnet(), "The C# language server needs the .NET SDK, and `dotnet` is not on the PATH");
    // What is left of an earlier install that lost its program; `dotnet tool
    // install` rolls back on failure, so it leaves nothing half done itself.
    let _ = std::fs::remove_dir_all(&dir);
    let mut command = Command::new(DOTNET);
    command
        .args(["tool", "install", "roslyn-language-server", "--version", VERSION, "--tool-path"])
        .arg(&dir)
        .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
        .env("DOTNET_NOLOGO", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(code_code_core::process::CREATE_NO_WINDOW);
    }
    let output = command.output().context("Could not run dotnet to install the C# language server")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let reason = match stderr.trim().is_empty() {
            true => stdout,
            false => stderr,
        };
        bail!("Could not install the C# language server: {}", reason.trim());
    }
    program_in(&dir).ok_or_else(|| anyhow!("The C# language server install has no launcher ({}) in {}", PROGRAMS.join(" or "), dir.display()))
}

/// Where code-code installs the language server, whether or not it is there yet.
fn installed_program() -> Option<PathBuf> {
    program_in(&install_dir()?)
}

/// .NET tool launchers can be native executables or Windows command scripts.
fn program_in(dir: &Path) -> Option<PathBuf> {
    PROGRAMS.iter().map(|program| dir.join(program)).find(|program| program.is_file())
}

/// A folder per version, so a newer code-code installs its own.
fn install_dir() -> Option<PathBuf> {
    Some(dirs::data_local_dir()?.join("code-code").join(format!("roslyn-language-server-{VERSION}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_installed_tool_launchers() {
        let dir = std::env::temp_dir().join(format!("code-code-roslyn-launchers-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(program_in(&dir), None);
        for program in PROGRAMS.iter().rev() {
            let path = dir.join(program);
            std::fs::write(&path, "").unwrap();
            assert_eq!(program_in(&dir), Some(path));
        }
        for program in PROGRAMS {
            std::fs::remove_file(dir.join(program)).unwrap();
        }
        std::fs::remove_dir(&dir).unwrap();
    }
}
