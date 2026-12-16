//! The files the app keeps its state in, in its folder: JSON, read whole and
//! written whole.

use std::path::Path;

use anyhow::{Context as _, Result};
use serde::Serialize;
use serde::de::DeserializeOwned;

/// What the file `path` holds; the default on a first start, before there is one.
pub(crate) fn load<T: Default + DeserializeOwned>(path: &Path) -> Result<T> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).with_context(|| format!("{} is damaged", path.display())),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(err) => Err(err).with_context(|| format!("couldn't read {}", path.display())),
    }
}

/// Write `value` to the file `path` whole, so that a crash leaves the old one or the new one.
pub(crate) fn save(path: &Path, value: &impl Serialize) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let written = path.with_extension("json.new");
    std::fs::write(&written, serde_json::to_vec_pretty(value)?)?;
    std::fs::rename(&written, path).with_context(|| format!("couldn't write {}", path.display()))
}
