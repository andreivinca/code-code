//! A home of a test's own for the code-codes it runs, with folders and a port of their own,
//! so they never meet the code-code of the user running it. Only where the environment
//! moves those folders: on Windows they are the user's own, whatever the environment says.

use std::path::{Path, PathBuf};

/// The home and folders of a code-code, removed when dropped.
pub struct Home {
    /// The folder they are in.
    _folder: tempfile::TempDir,
    /// That folder by its real path, as code-code names folders: macOS's
    /// temporary folder is reached through a link.
    pub root: PathBuf,
}

impl Home {
    /// A home whose code-code serves MCP on `port` and has `machines` added, as its state
    /// keeps them.
    pub fn new(port: u16, machines: serde_json::Value) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let root = code_code_core::paths::canonical(folder.path()).unwrap();
        for dir in ["home/work/api", "home/work/web", "config", "data", "run", "state", "cache", "bin"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(root.join("run"), std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let config = app_dir(&root, "config");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(config.join("state.json"), serde_json::json!({ "mcp_port": port, "machines": machines }).to_string()).unwrap();
        Self { _folder: folder, root }
    }
}

/// A port nothing listens on.
pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// code-code's folder that the XDG variable of `xdg` (`config`, `run`) moves
/// into the computer in `root`. macOS keeps both in the home's Application Support.
pub fn app_dir(root: &Path, xdg: &str) -> PathBuf {
    if cfg!(target_os = "macos") {
        root.join("home/Library/Application Support/code-code")
    } else {
        root.join(xdg).join("code-code")
    }
}

/// The variables that give code-code the home and folders of the computer in `root`.
pub fn environment(root: &Path) -> [(&'static str, PathBuf); 7] {
    [
        ("HOME", root.join("home")),
        ("AGENT_CHAT_HOME", root.join("chat")),
        ("XDG_CONFIG_HOME", root.join("config")),
        ("XDG_DATA_HOME", root.join("data")),
        ("XDG_RUNTIME_DIR", root.join("run")),
        ("XDG_STATE_HOME", root.join("state")),
        ("XDG_CACHE_HOME", root.join("cache")),
    ]
}
