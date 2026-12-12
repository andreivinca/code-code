//! The Rust debugger: CodeLLDB, the debug adapter behind VS Code's LLDB
//! debugging, with its own LLDB. Its VS Code extension package is downloaded on
//! first use into code-code's folder of the user's local app data. It runs as a
//! server, and shows Rust's strings, vectors and maps as Rust names them.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{anyhow, ensure};
use code_code_core::debugger::free_port;
use code_code_core::install::{download_and_unpack, find_or_install, versioned_dir};
use code_code_core::paths::program_name;
use code_code_core::plugin::{DebugAdapter, DebugLaunch};
use serde_json::json;

/// The CodeLLDB release to download.
const VERSION: &str = "1.12.3";

/// The scopes CodeLLDB lists beside a frame's own variables: every static and
/// global of the program, and the processor's registers.
const SKIPPED_SCOPES: [&str; 3] = ["Static", "Global", "Registers"];

/// Apps that start together must not download it twice at once.
static INSTALLING: Mutex<()> = Mutex::new(());

/// The adapter, when it has been downloaded.
pub fn find_codelldb() -> Option<PathBuf> {
    install_dir().map(|dir| program_in(&dir)).filter(|program| program.is_file())
}

/// The adapter, downloaded first when it is not there. Takes a while the first
/// time, so call it off the UI thread.
pub fn ensure_codelldb() -> anyhow::Result<PathBuf> {
    find_or_install(&INSTALLING, find_codelldb, install)
}

/// Download the adapter's package and unpack it into its folder.
fn install() -> anyhow::Result<PathBuf> {
    let platform = platform().ok_or_else(|| anyhow!("There is no Rust debugger (CodeLLDB) for this system"))?;
    let dir = install_dir().ok_or_else(|| anyhow!("There is no local app data folder to download the Rust debugger to"))?;
    let url = format!("https://github.com/vadimcn/codelldb/releases/download/v{VERSION}/codelldb-{platform}.vsix");
    download_and_unpack(&url, &dir, "the Rust debugger (CodeLLDB)")?;
    let program = program_in(&dir);
    ensure!(program.is_file(), "The Rust debugger download has no {}", program.display());
    make_executable(&dir.join("extension"))?;
    Ok(program)
}

/// How CodeLLDB runs `program`, built from the program `name`, in `dir`; a panic pauses it.
pub fn launch(program: &Path, dir: &Path, name: &str) -> anyhow::Result<DebugLaunch> {
    let adapter = ensure_codelldb()?;
    let port = free_port()?;
    Ok(DebugLaunch {
        adapter: DebugAdapter::Server { program: adapter, args: vec!["--port".into(), port.to_string()], port },
        adapter_id: "lldb".into(),
        launch: json!({
            "type": "lldb",
            "request": "launch",
            "name": name,
            "program": program,
            "args": [],
            "cwd": dir,
            "sourceLanguages": ["rust"],
            "terminal": "console",
            "_adapterSettings": { "consoleMode": "evaluate" },
        }),
        exception_filters: vec!["rust_panic".into()],
        skipped_scopes: SKIPPED_SCOPES.map(str::to_string).to_vec(),
    })
}

/// The release's name for this system, as its packages are named.
fn platform() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("linux-x64"),
        ("linux", "aarch64") => Some("linux-arm64"),
        ("macos", "x86_64") => Some("darwin-x64"),
        ("macos", "aarch64") => Some("darwin-arm64"),
        ("windows", "x86_64") => Some("win32-x64"),
        _ => None,
    }
}

/// The package keeps no file modes: its programs and LLDB's libraries must be made
/// runnable again.
#[cfg(unix)]
fn make_executable(extension: &Path) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    for folder in [extension.join("adapter"), extension.join("lldb").join("bin"), extension.join("lldb").join("lib")] {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten().filter(|entry| entry.path().is_file()) {
            std::fs::set_permissions(entry.path(), std::fs::Permissions::from_mode(0o755))?;
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn make_executable(_extension: &Path) -> anyhow::Result<()> {
    Ok(())
}

/// The adapter in `dir`, the folder its package is unpacked into.
fn program_in(dir: &Path) -> PathBuf {
    dir.join("extension").join("adapter").join(program_name("codelldb"))
}

/// A folder per version, so a newer code-code downloads its own.
fn install_dir() -> Option<PathBuf> {
    versioned_dir("codelldb", VERSION)
}
