//! Which process is this machine's core, the one engine that runs the user's projects, and
//! where it is. The core holds a lock beside the state file it saves, which the system takes
//! back however the core ends, so that there is never a second one whatever ports are free.
//! Only the lock's holder says where the core is, for the UIs and commands of this machine.

use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

use crate::paths;

/// How long the core before this one gets to end.
const ENDS_WITHIN: Duration = Duration::from_secs(5);

/// Where the core takes connections, on ports of `127.0.0.1`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreAddress {
    /// The port UIs attach to.
    pub port: u16,
    /// What a connection to `port` starts with.
    pub token: String,
    /// The port agents reach over MCP.
    pub mcp_port: u16,
}

impl CoreAddress {
    /// Where the core of this machine says it is; `None` when none runs. One that was killed
    /// leaves its address behind, which counts only while a process holds the lock.
    pub fn read() -> Option<Self> {
        Self::read_in(&paths::config_dir()?)
    }

    fn read_in(dir: &Path) -> Option<Self> {
        if !is_seat_taken(dir) {
            return None;
        }
        serde_json::from_slice(&std::fs::read(address_file(dir)).ok()?).ok()
    }
}

/// What makes this process the core of this machine, for as long as it is kept.
pub struct CoreSeat {
    /// Locked until it is closed.
    _lock: File,
    dir: PathBuf,
}

impl CoreSeat {
    /// Become this machine's core; `None` when another process is, and goes on being it.
    pub fn take() -> anyhow::Result<Option<Self>> {
        let dir = paths::config_dir().context("There is no folder for code-code's settings")?;
        Self::take_in(dir, ENDS_WITHIN).context("Could not lock code-code's settings")
    }

    /// [`Self::take`] with the settings in `dir`, waiting for `patience` while another
    /// process is the core.
    fn take_in(dir: PathBuf, patience: Duration) -> io::Result<Option<Self>> {
        std::fs::create_dir_all(&dir)?;
        let lock = File::options().create(true).truncate(false).write(true).open(lock_file(&dir))?;
        let asked = Instant::now();
        loop {
            match lock.try_lock() {
                Ok(()) => break,
                Err(TryLockError::WouldBlock) if asked.elapsed() < patience => std::thread::sleep(Duration::from_millis(50)),
                Err(TryLockError::WouldBlock) => return Ok(None),
                Err(TryLockError::Error(error)) => return Err(error),
            }
        }
        let seat = Self { _lock: lock, dir };
        seat.withdraw();
        Ok(Some(seat))
    }

    /// Say that this core is at `address`.
    pub fn publish(&self, address: &CoreAddress) -> io::Result<()> {
        code_code_storage::save_json(&address_file(&self.dir), address)
    }

    /// Leave no address, neither this core's nor that of one that was killed.
    fn withdraw(&self) {
        let _ = std::fs::remove_file(address_file(&self.dir));
    }
}

impl Drop for CoreSeat {
    fn drop(&mut self) {
        self.withdraw();
    }
}

/// Whether a process is the core with the settings in `dir`. Asking shares the lock for a
/// moment, so that others asking meanwhile hear the same; [`CoreSeat::take_in`] waits it out.
fn is_seat_taken(dir: &Path) -> bool {
    File::open(lock_file(dir)).is_ok_and(|lock| matches!(lock.try_lock_shared(), Err(TryLockError::WouldBlock)))
}

fn lock_file(dir: &Path) -> PathBuf {
    dir.join("core.lock")
}

fn address_file(dir: &Path) -> PathBuf {
    dir.join("core.json")
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{CoreAddress, CoreSeat};
    use crate::testing::Scratch;

    fn address(mcp_port: u16) -> CoreAddress {
        CoreAddress { port: 1, token: "t0ken".into(), mcp_port }
    }

    #[test]
    fn one_process_is_the_core_until_it_ends() {
        let scratch = Scratch::new("core-seat");
        let dir = scratch.0.clone();
        let take = |patience| CoreSeat::take_in(dir.clone(), patience).unwrap();
        let first = take(Duration::ZERO).unwrap();
        first.publish(&address(2)).unwrap();
        assert!(take(Duration::ZERO).is_none());
        assert_eq!(CoreAddress::read_in(&dir), Some(address(2)));

        let ending = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            drop(first);
        });
        let next = take(Duration::from_secs(10));
        ending.join().unwrap();
        assert!(next.is_some());
        assert_eq!(CoreAddress::read_in(&dir), None);
    }

    #[test]
    fn the_address_a_killed_core_left_is_never_given() {
        let scratch = Scratch::new("core-seat");
        let dir = scratch.0.clone();
        let take = || CoreSeat::take_in(dir.clone(), Duration::ZERO).unwrap().unwrap();
        drop(take());
        code_code_storage::save_json(&super::address_file(&dir), &address(3)).unwrap();
        assert_eq!(CoreAddress::read_in(&dir), None);
        let _seat = take();
        assert_eq!(CoreAddress::read_in(&dir), None);
    }
}
