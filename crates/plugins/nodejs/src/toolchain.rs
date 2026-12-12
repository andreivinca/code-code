//! Node.js as the user installed it: `node`, which the debugger runs on, and `npm`,
//! which installs the TypeScript language server.

use std::path::PathBuf;

use code_code_core::paths::{find_on_path, find_program};

use crate::package::PackageManager;

/// `node` on the `PATH`.
pub fn find_node() -> Option<PathBuf> {
    find_program("node")
}

/// `npm` on the `PATH`.
pub fn find_npm() -> Option<PathBuf> {
    find_on_path(&PackageManager::Npm.program())
}
