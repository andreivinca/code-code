//! The .NET debugger: netcoredbg, Samsung's open-source debug adapter. It is found
//! next to code-code or on the `PATH`, or downloaded on first use into code-code's
//! folder of the user's local app data.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{anyhow, ensure};
use code_code_core::install::{download_and_unpack, find_or_install, versioned_dir};
use code_code_core::paths::{find_program, program_name};
use code_code_core::plugin::{DebugAdapter, DebugLaunch};
use serde_json::json;

use crate::solution::{LaunchTarget, RunProfile, RunTarget};

/// The program's name, without `.exe`.
const NAME: &str = "netcoredbg";

/// The netcoredbg release to download; the release packages ship the same one.
const VERSION: &str = "3.2.0-1092";

/// Apps that start together must not download it twice at once.
static INSTALLING: Mutex<()> = Mutex::new(());

/// netcoredbg in the `netcoredbg` folder next to code-code (where the release
/// packages put it), else on the `PATH`, else where code-code downloaded it.
pub fn find_netcoredbg() -> Option<PathBuf> {
    let bundled = std::env::current_exe().ok().and_then(|exe| exe.parent().map(program_in));
    let on_path = || find_program(NAME);
    let downloaded = || install_dir().map(|dir| program_in(&dir)).filter(|p| p.is_file());
    bundled.filter(|p| p.is_file()).or_else(on_path).or_else(downloaded)
}

/// netcoredbg, downloaded first when it is nowhere to be found. Blocks while it
/// downloads, so call it off the UI thread.
pub fn ensure_netcoredbg() -> anyhow::Result<PathBuf> {
    match find_netcoredbg() {
        Some(program) => Ok(program),
        None => install(),
    }
}

/// How netcoredbg launches what MSBuild said: a `coreclr` launch that stops, like
/// Visual Studio, where the app's own code leaves an exception unhandled.
pub fn launch(target: &RunTarget, profile: Option<&RunProfile>, configuration: &str) -> anyhow::Result<DebugLaunch> {
    let adapter = ensure_netcoredbg()?;
    let launch = LaunchTarget::resolve(target, profile, configuration)?;
    Ok(DebugLaunch {
        adapter: DebugAdapter::Stdio { program: adapter, args: vec!["--interpreter=vscode".into()] },
        adapter_id: "coreclr".into(),
        launch: json!({
            "program": launch.program,
            "args": launch.args,
            "cwd": launch.cwd,
            "env": launch.env,
            "stopAtEntry": false,
            "justMyCode": true,
        }),
        exception_filters: vec!["user-unhandled".into()],
        skipped_scopes: Vec::new(),
    })
}

/// Download and unpack netcoredbg, unless that is done already. Takes a while
/// the first time, so call it off the UI thread.
fn install() -> anyhow::Result<PathBuf> {
    let dir = install_dir().ok_or_else(|| anyhow!("There is no local app data folder to download netcoredbg to"))?;
    find_or_install(&INSTALLING, || Some(program_in(&dir)).filter(|program| program.is_file()), || download(&dir))
}

/// Download this system's release and unpack it into `dir`.
fn download(dir: &Path) -> anyhow::Result<PathBuf> {
    let asset = asset().ok_or_else(|| anyhow!("netcoredbg has no build for {} on {}", std::env::consts::OS, std::env::consts::ARCH))?;
    let url = format!("https://github.com/Samsung/netcoredbg/releases/download/{VERSION}/{asset}");
    download_and_unpack(&url, dir, "netcoredbg")?;
    let program = program_in(dir);
    ensure!(program.is_file(), "The netcoredbg download has no {}", program.display());
    Ok(program)
}

/// Where netcoredbg is in `dir`: the folder a release is unpacked into, or the one
/// code-code is in. Whether or not it is there yet.
fn program_in(dir: &Path) -> PathBuf {
    dir.join(NAME).join(program_name(NAME))
}

/// A folder per version, so a newer code-code downloads its own.
fn install_dir() -> Option<PathBuf> {
    versioned_dir(NAME, VERSION)
}

/// The release file for this system.
fn asset() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("netcoredbg-win64.zip"),
        ("linux", "x86_64") => Some("netcoredbg-linux-amd64.tar.gz"),
        ("linux", "aarch64") => Some("netcoredbg-linux-arm64.tar.gz"),
        ("macos", "aarch64") => Some("netcoredbg-osx-arm64.zip"),
        _ => None,
    }
}
