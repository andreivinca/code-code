//! Installing the tools plugins need into code-code's folder of the user's local
//! app data: downloading and unpacking a release, and running an installer.
//! Downloads use the `curl` and `tar` every supported system has (on Windows,
//! the ones in System32); zip archives (`.zip`, `.vsix`) are unpacked here.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context as _, anyhow};

use crate::process;

/// code-code's folder for `name` (a tool and its version) in the user's local app data.
pub fn tool_dir(name: &str) -> Option<PathBuf> {
    Some(dirs::data_local_dir()?.join("code-code").join(name))
}

/// code-code's folder for the release `version` of the tool `name`: a folder per
/// version, so a newer code-code installs its own.
pub fn versioned_dir(name: &str, version: &str) -> Option<PathBuf> {
    tool_dir(&format!("{name}-{version}"))
}

/// What `find` finds or, when it finds nothing, what `install` installs. `lock` is
/// held meanwhile, so two callers at once install only once.
pub fn find_or_install(lock: &Mutex<()>, find: impl Fn() -> Option<PathBuf>, install: impl FnOnce() -> anyhow::Result<PathBuf>) -> anyhow::Result<PathBuf> {
    let _installing = lock.lock().unwrap_or_else(|e| e.into_inner());
    match find() {
        Some(program) => Ok(program),
        None => install(),
    }
}

/// Install a tool into `dir`, replacing what is there: `fill` fills a new folder
/// beside `dir`, which takes its place at the end, so an interrupted install never
/// leaves half a tool. `what` names the tool in errors.
pub fn install_into(dir: &Path, what: &str, fill: impl FnOnce(&Path) -> anyhow::Result<()>) -> anyhow::Result<()> {
    let name = dir.file_name().ok_or_else(|| anyhow!("{} is no folder to install {what} to", dir.display()))?;
    let partial = dir.with_file_name(format!("{}.partial", name.to_string_lossy()));
    let _ = std::fs::remove_dir_all(&partial);
    std::fs::create_dir_all(&partial).with_context(|| format!("Could not create {}", partial.display()))?;
    fill(&partial)?;
    // What is left of an earlier install that lost its program.
    let _ = std::fs::remove_dir_all(dir);
    std::fs::rename(&partial, dir).with_context(|| format!("Could not move {what} to {}", dir.display()))
}

/// Download the archive at `url` and unpack it into `dir`, replacing what is there.
/// It is unpacked beside `dir` and moved in place at the end, so an interrupted
/// download never leaves a half-installed tool. `what` names the tool in errors.
pub fn download_and_unpack(url: &str, dir: &Path, what: &str) -> anyhow::Result<()> {
    install_into(dir, what, |partial| {
        let file_name = url.rsplit('/').next().filter(|name| !name.is_empty()).unwrap_or("download");
        let archive = partial.join(file_name);
        run_quietly(&system_tool("curl"), &["-fsSL", "--retry", "2", "-o", &archive.to_string_lossy(), url]).with_context(|| format!("Could not download {what}"))?;
        if is_zip(&archive) {
            unzip(&archive, partial).with_context(|| format!("Could not unpack {what}"))?;
        } else {
            run_quietly(&system_tool("tar"), &["-xf", &archive.to_string_lossy(), "-C", &partial.to_string_lossy()]).with_context(|| format!("Could not unpack {what}"))?;
        }
        std::fs::remove_file(&archive)?;
        Ok(())
    })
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
pub(crate) fn system_tool(name: &str) -> PathBuf {
    match std::env::var_os("SystemRoot").filter(|_| cfg!(windows)) {
        Some(root) => Path::new(&root).join("System32").join(format!("{name}.exe")),
        None => PathBuf::from(name),
    }
}
