//! Finding the debug adapter: netcoredbg, Samsung's open-source .NET debugger.

use std::path::PathBuf;

use super::install;

pub(super) const PROGRAM: &str = if cfg!(windows) {
    "netcoredbg.exe"
} else {
    "netcoredbg"
};

/// netcoredbg in the `netcoredbg` folder next to code-code (where the release
/// packages put it), else on the `PATH`, else where code-code downloaded it.
pub fn find_netcoredbg() -> Option<PathBuf> {
    let bundled = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|dir| dir.join("netcoredbg").join(PROGRAM)));
    let on_path = || std::env::var_os("PATH").and_then(|paths| std::env::split_paths(&paths).map(|dir| dir.join(PROGRAM)).find(|p| p.is_file()));
    let downloaded = || install::installed_program().filter(|p| p.is_file());
    bundled.filter(|p| p.is_file()).or_else(on_path).or_else(downloaded)
}

/// netcoredbg, downloaded first when it is nowhere to be found. Blocks while it
/// downloads, so call it off the UI thread.
pub fn ensure_netcoredbg() -> anyhow::Result<PathBuf> {
    match find_netcoredbg() {
        Some(program) => Ok(program),
        None => install::install(),
    }
}
