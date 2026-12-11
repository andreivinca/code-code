//! Installing the tools plugins need into code-code's folder of the user's local
//! app data: downloading and unpacking a release, and running an installer.
//! Downloads use the `curl` and `tar` every supported system has (on Windows,
//! the ones in System32); zip archives (`.zip`, `.vsix`) are unpacked here.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, anyhow};

use crate::process;

/// code-code's folder for `name` (a tool and its version) in the user's local app data.
pub fn tool_dir(name: &str) -> Option<PathBuf> {
    Some(dirs::data_local_dir()?.join("code-code").join(name))
}

/// Download the archive at `url` and unpack it into `dir`, replacing what is there.
/// It is unpacked beside `dir` and moved in place at the end, so an interrupted
/// download never leaves a half-installed tool. `what` names the tool in errors.
pub fn download_and_unpack(url: &str, dir: &Path, what: &str) -> anyhow::Result<()> {
    let name = dir.file_name().ok_or_else(|| anyhow!("{} is no folder to install {what} to", dir.display()))?;
    let partial = dir.with_file_name(format!("{}.partial", name.to_string_lossy()));
    let _ = std::fs::remove_dir_all(&partial);
    std::fs::create_dir_all(&partial).with_context(|| format!("Could not create {}", partial.display()))?;
    let file_name = url.rsplit('/').next().filter(|name| !name.is_empty()).unwrap_or("download");
    let archive = partial.join(file_name);
    run_quietly(&system_tool("curl"), &["-fsSL", "--retry", "2", "-o", &archive.to_string_lossy(), url]).with_context(|| format!("Could not download {what}"))?;
    if is_zip(&archive) {
        unzip(&archive, &partial).with_context(|| format!("Could not unpack {what}"))?;
    } else {
        run_quietly(&system_tool("tar"), &["-xf", &archive.to_string_lossy(), "-C", &partial.to_string_lossy()]).with_context(|| format!("Could not unpack {what}"))?;
    }
    std::fs::remove_file(&archive)?;
    // What is left of an earlier install that lost its program.
    let _ = std::fs::remove_dir_all(dir);
    std::fs::rename(&partial, dir).with_context(|| format!("Could not move {what} to {}", dir.display()))
}

/// Run `program` with `args` without a window, and fail with what it printed to stderr.
pub fn run_quietly(program: &Path, args: &[&str]) -> anyhow::Result<()> {
    let mut command = process::command(program);
    command.args(args);
    process::output_of(command).map(drop)
}

/// Whether `archive` is a zip archive (a `.vsix` is one), by its name.
fn is_zip(archive: &Path) -> bool {
    matches!(crate::paths::extension(archive).as_str(), "zip" | "vsix")
}

/// Unpack the zip `archive` into `dir`.
fn unzip(archive: &Path, dir: &Path) -> anyhow::Result<()> {
    let file = std::fs::File::open(archive)?;
    zip::ZipArchive::new(file)?.extract(dir)?;
    Ok(())
}

/// On Windows the System32 copy, not whatever else is on the `PATH` (Git's `tar`
/// cannot unpack a `.zip`).
fn system_tool(name: &str) -> PathBuf {
    match std::env::var_os("SystemRoot").filter(|_| cfg!(windows)) {
        Some(root) => Path::new(&root).join("System32").join(format!("{name}.exe")),
        None => PathBuf::from(name),
    }
}
