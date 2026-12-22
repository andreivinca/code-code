//! Where a running code-code takes connections from code-codes of other machines:
//! a port of `127.0.0.1`, and the token a connection must start with. Both are in
//! a file only the user can read, which a code-code that connects over ssh reads on
//! their behalf.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::Write;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Endpoint {
    pub port: u16,
    pub token: String,
}

impl Endpoint {
    /// An endpoint on `port` with a new token nobody can guess.
    pub fn new(port: u16) -> Self {
        Self { port, token: new_token() }
    }

    /// The endpoint of the code-code running here, if one wrote it.
    pub fn read() -> Option<Self> {
        let text = std::fs::read_to_string(path()?).ok()?;
        serde_json::from_str(&text).ok()
    }

    /// What a connection to the endpoint says before anything else.
    pub fn greeting(&self) -> String {
        format!("{}\n", self.token)
    }

    /// Tell the code-codes that connect over ssh where this code-code is.
    pub fn publish(&self) -> anyhow::Result<()> {
        let path = path().ok_or_else(|| anyhow::anyhow!("No folder for the endpoint file"))?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&path)?;
        file.write_all(serde_json::to_string(self)?.as_bytes())?;
        Ok(())
    }

    /// The endpoint file goes with this code-code, unless another one wrote its own since.
    pub fn withdraw(&self) {
        if Self::read().as_ref() == Some(self) && let Some(path) = path() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// A token nobody can guess, that a connection to this machine's code-code starts with.
pub fn new_token() -> String {
    let random = || RandomState::new().build_hasher().finish();
    format!("{:016x}{:016x}", random(), random())
}

fn path() -> Option<PathBuf> {
    let dir = dirs::runtime_dir().or_else(dirs::data_local_dir)?;
    Some(dir.join("code-code").join("remote.json"))
}
