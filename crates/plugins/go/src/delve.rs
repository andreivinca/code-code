//! The Go debugger: Delve's debug adapter (`dlv dap`), a server for one session
//! that runs the program code-code built and sends its output as the session's.

use std::path::Path;

use code_code_core::debugger::free_port;
use code_code_core::plugin::{DebugAdapter, DebugLaunch};
use serde_json::json;

use crate::toolchain;

/// How Delve runs `program`, built from the package `name`, in `dir`.
pub fn launch(program: &Path, dir: &Path, name: &str) -> anyhow::Result<DebugLaunch> {
    let delve = toolchain::ensure_delve()?;
    let port = free_port()?;
    Ok(DebugLaunch {
        adapter: DebugAdapter::Server { program: delve, args: vec!["dap".into(), "--listen".into(), format!("127.0.0.1:{port}")], port },
        adapter_id: "go".into(),
        launch: json!({
            "type": "go",
            "request": "launch",
            "name": name,
            "mode": "exec",
            "program": program,
            "cwd": dir,
            // The program's output comes as the session's, not on Delve's own stdout.
            "outputMode": "remote",
        }),
        exception_filters: Vec::new(),
        skipped_scopes: Vec::new(),
    })
}
