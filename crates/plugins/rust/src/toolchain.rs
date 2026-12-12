//! The Rust toolchain: `cargo` and `rustup`, found on the `PATH` or in Cargo's
//! home (`~/.cargo/bin`, where rustup puts them but a desktop session may not
//! look).

use std::path::PathBuf;

use anyhow::anyhow;
use code_code_core::paths::{find_on_path, program_name};

/// `cargo`, or why there is none.
pub fn require_cargo() -> anyhow::Result<PathBuf> {
    find_cargo().ok_or_else(|| anyhow!("Rust is not installed: there is no `cargo` on the PATH or in ~/.cargo/bin (get it from https://rustup.rs)"))
}

pub fn find_cargo() -> Option<PathBuf> {
    find_tool("cargo")
}

/// `rustup`, which adds components to the toolchain.
pub fn find_rustup() -> Option<PathBuf> {
    find_tool("rustup")
}

/// `name` on the `PATH`, else in Cargo's home.
fn find_tool(name: &str) -> Option<PathBuf> {
    let program = program_name(name);
    find_on_path(&program).or_else(|| cargo_home().map(|home| home.join("bin").join(&program)).filter(|path| path.is_file()))
}

/// `CARGO_HOME`, else `~/.cargo`.
fn cargo_home() -> Option<PathBuf> {
    std::env::var_os("CARGO_HOME").map(PathBuf::from).or_else(|| dirs::home_dir().map(|home| home.join(".cargo")))
}
