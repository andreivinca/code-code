//! The JavaScript debugger: js-debug, the debug adapter behind VS Code's
//! JavaScript debugging, downloaded on first use into code-code's folder of the
//! user's local app data. It runs on Node.js as a server, one session per process.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{anyhow, ensure};
use code_code_core::debugger::free_port;
use code_code_core::install::{download_and_unpack, find_or_install, versioned_dir};
use code_code_core::plugin::{DebugAdapter, DebugLaunch};
use serde_json::json;

use crate::package::PackageManager;
use crate::toolchain;

/// The js-debug release to download.
const VERSION: &str = "1.140.1";

/// Apps that start together must not download it twice at once.
static INSTALLING: Mutex<()> = Mutex::new(());

/// The debug server's script, when it has been downloaded.
pub fn find_js_debug() -> Option<PathBuf> {
    install_dir().map(|dir| program_in(&dir)).filter(|script| script.is_file())
}

/// The debug server's script, downloaded first when it is not there. Takes a
/// while the first time, so call it off the UI thread.
pub fn ensure_js_debug() -> anyhow::Result<PathBuf> {
    find_or_install(&INSTALLING, find_js_debug, install)
}

/// Download the debugger's release and unpack it into its folder.
fn install() -> anyhow::Result<PathBuf> {
    let dir = install_dir().ok_or_else(|| anyhow!("There is no local app data folder to download the JavaScript debugger to"))?;
    let url = format!("https://github.com/microsoft/vscode-js-debug/releases/download/v{VERSION}/js-debug-dap-v{VERSION}.tar.gz");
    download_and_unpack(&url, &dir, "the JavaScript debugger")?;
    let script = program_in(&dir);
    ensure!(script.is_file(), "The JavaScript debugger download has no {}", script.display());
    Ok(script)
}

/// How js-debug runs `script` of the package in `dir` with its package manager:
/// every Node.js process the script starts is a debug session of its own, and an
/// uncaught exception pauses it.
pub fn launch(dir: &Path, manager: PackageManager, script: &str) -> anyhow::Result<DebugLaunch> {
    let server = ensure_js_debug()?;
    let node = toolchain::find_node().ok_or_else(|| anyhow!("The JavaScript debugger runs on Node.js, and `node` is not on the PATH"))?;
    let port = free_port()?;
    Ok(DebugLaunch {
        adapter: DebugAdapter::Server {
            program: node,
            args: vec![server.to_string_lossy().into_owned(), port.to_string(), "127.0.0.1".into()],
            port,
        },
        adapter_id: "pwa-node".into(),
        launch: json!({
            "type": "pwa-node",
            "request": "launch",
            "name": script,
            "runtimeExecutable": manager.name(),
            "runtimeArgs": ["run", script],
            "cwd": dir,
            "console": "internalConsole",
            "outputCapture": "std",
            "skipFiles": ["<node_internals>/**"],
            // The package manager's own packages ship source map comments without the maps.
            "resolveSourceMapLocations": ["**", "!**/node_modules/**"],
        }),
        exception_filters: vec!["uncaught".into()],
        skipped_scopes: Vec::new(),
    })
}

/// The debug server's script in `dir`, the folder its release is unpacked into.
fn program_in(dir: &Path) -> PathBuf {
    dir.join("js-debug").join("src").join("dapDebugServer.js")
}

/// A folder per version, so a newer code-code downloads its own.
fn install_dir() -> Option<PathBuf> {
    versioned_dir("js-debug", VERSION)
}
