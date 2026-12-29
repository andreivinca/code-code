//! The version of the messages, and what the code-code at the other end of a
//! connection knows of them.

use serde::{Deserialize, Serialize};

/// The version of these messages, and of what they carry
/// ([`WorkspaceUpdate`](crate::WorkspaceUpdate), the workspace's `Command` and `Reply`).
/// Raise it whenever any of them changes shape: two code-codes that speak different ones
/// connect all the same, and the machine shows a warning ([`Peer::mismatch`]); what one
/// says that the other doesn't know fails.
/// Version 2 groups the pre-release thread and terminal changes together.
/// Version 4 adds the workspace's `OpenTerminalIn` and `FileBytes`.
/// Version 5 adds how busy a machine is.
pub const PROTOCOL: u32 = 5;

/// The first protocol where a machine says how busy it is
/// ([`Request::WatchLoad`](crate::Request::WatchLoad)).
pub const MACHINE_LOAD: u32 = 5;

/// The first protocol with what the UIs of a machine say to its own code-code, which they
/// show: they serve it their window ([`Request::AttachWindow`](crate::Request::AttachWindow)),
/// change its lists of projects and of machines, and stop it
/// ([`Request::Stop`](crate::Request::Stop)).
pub const OWN_UIS: u32 = 3;

/// The first protocol where what `ssh` asks to reach a machine added there, its
/// password, is asked of the client that opened the tunnel
/// ([`ServerMessage::TunnelAsks`](crate::ServerMessage::TunnelAsks)).
pub const TUNNEL_QUESTIONS: u32 = 3;

/// Per-client editor subscriptions and stable document IDs for tab gestures.
pub const PRIVATE_EDITORS: u32 = 3;

/// The first protocol with independent terminal subscriptions.
pub const TERMINAL_WATCH: u32 = 2;

/// The first [`PROTOCOL`] that shows the workspaces of chat threads, found as of where the
/// client last heard the thread works
/// ([`Request::AttachThread`](crate::Request::AttachThread) and
/// [`Request::ThreadTool`](crate::Request::ThreadTool) check the revision), that lists the
/// workspaces a new chat thread can work in and sets one up as a person chooses
/// ([`Request::ThreadChoices`](crate::Request::ThreadChoices),
/// [`Request::ConfigureThread`](crate::Request::ConfigureThread)), and that closes a
/// project only as reviewed ([`Request::ReviewClose`](crate::Request::ReviewClose)).
pub const THREADS: u32 = 2;

/// The first code-code whose [`PROTOCOL`] counts from 1 again: the numbers older ones say
/// (up to 10) are of messages that no longer exist.
const RENUMBERED_IN: [u32; 3] = [0, 0, 26];

/// The code-code at one end of a connection, as it says it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peer {
    /// Its version, for people.
    pub version: String,
    /// The [`PROTOCOL`] it speaks; `None` from code-codes older than the number.
    #[serde(default)]
    pub protocol: Option<u32>,
}

impl Peer {
    /// This code-code.
    pub fn this() -> Self {
        Self { version: env!("CARGO_PKG_VERSION").to_string(), protocol: Some(PROTOCOL) }
    }

    /// Whether it speaks protocol `since`, or a later one.
    pub fn speaks(&self, since: u32) -> bool {
        self.protocol().is_some_and(|theirs| theirs >= since)
    }

    /// Fail when it is too old for `doing`, which needs protocol `since`.
    pub fn ensure(&self, since: u32, doing: &str) -> anyhow::Result<()> {
        anyhow::ensure!(self.speaks(since), "code-code {} there is too old to {doing}: update it there", self.version);
        Ok(())
    }

    /// The warning to show of its machine, unless it speaks this code-code's protocol.
    pub fn mismatch(&self) -> Option<String> {
        if self.protocol() == Some(PROTOCOL) {
            return None;
        }
        let theirs = self.protocol().map_or_else(|| "an older protocol".to_owned(), |theirs| format!("protocol {theirs}"));
        Some(format!("code-code {} there speaks {theirs}, this one speaks {PROTOCOL}: what one says that the other doesn't know fails", self.version))
    }

    /// The protocol it speaks, by the numbers in use now.
    fn protocol(&self) -> Option<u32> {
        self.protocol.filter(|_| !self.is_before_renumbering())
    }

    fn is_before_renumbering(&self) -> bool {
        let numbers: Vec<u32> = self.version.split('.').map_while(|number| number.parse().ok()).collect();
        numbers.len() == RENUMBERED_IN.len() && numbers[..] < RENUMBERED_IN[..]
    }
}

#[cfg(test)]
mod tests {
    use super::{PRIVATE_EDITORS, PROTOCOL, Peer, THREADS};

    fn peer(version: &str, protocol: Option<u32>) -> Peer {
        Peer { version: version.into(), protocol }
    }

    #[test]
    fn a_peer_speaks_its_protocol_and_the_earlier_ones() {
        assert!(Peer::this().speaks(PROTOCOL) && Peer::this().mismatch().is_none());
        assert!(!peer("0.0.26", Some(1)).speaks(THREADS));
        assert!(!peer("0.0.25", None).speaks(1));
        let refused = peer("0.0.26", Some(1)).ensure(THREADS, "show a chat thread's workspace").unwrap_err().to_string();
        assert!(refused.contains("too old") && refused.contains("0.0.26"), "{refused}");
        assert!(peer("9.0.0", Some(PROTOCOL + 1)).mismatch().unwrap().contains(&format!("protocol {}", PROTOCOL + 1)));
    }

    #[test]
    fn the_numbers_of_the_first_code_codes_are_not_taken_for_the_ones_in_use() {
        for (version, protocol) in [("0.0.13", 2), ("0.0.14", 4), ("0.0.25", 10)] {
            let old = peer(version, Some(protocol));
            assert!(!old.speaks(THREADS) && !old.speaks(PRIVATE_EDITORS), "{version}");
            assert!(old.mismatch().unwrap().contains("an older protocol"), "{version}");
        }
        assert!(peer("0.0.27", Some(2)).speaks(THREADS));
        assert!(peer("0.1.0", Some(PROTOCOL)).speaks(PROTOCOL));
    }
}
