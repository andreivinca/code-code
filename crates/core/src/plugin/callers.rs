//! Who connects to a machine: the code-codes of other machines and the phones, as they say
//! they are, those it keeps out, and what its user does about them.

use serde::{Deserialize, Serialize};

use super::remote::this_computer;

/// A code-code that connects to another one, as it says it is.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Caller {
    /// The computer or phone it runs on, for people (`me@workpc`); empty from a code-code
    /// older than this.
    #[serde(default)]
    pub computer: String,
    /// What tells it from every other code-code, the same each time it connects; `None`
    /// from a code-code older than this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    /// Whether it runs on a phone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub phone: bool,
}

impl Caller {
    /// A code-code on `computer` that does not say what tells it from others.
    pub fn named(computer: &str) -> Self {
        Self { computer: computer.to_string(), ..Self::default() }
    }

    /// The code-code of this computer, told from others by `identity`.
    pub fn this(identity: Option<String>) -> Self {
        Self { identity, ..Self::named(&this_computer()) }
    }

    /// Whether `other` is the same code-code: by what tells it from others, or by its
    /// computer's name while one of the two does not say that.
    pub fn is(&self, other: &Caller) -> bool {
        match (&self.identity, &other.identity) {
            (Some(own), Some(other)) => own == other,
            _ => !self.computer.is_empty() && self.computer == other.computer,
        }
    }

    /// What names it in a [`CallerChange`]: its identity, or its computer without one.
    pub fn key(&self) -> &str {
        self.identity.as_deref().unwrap_or(&self.computer)
    }
}

/// A connection to a machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connected {
    #[serde(flatten)]
    pub caller: Caller,
    /// The computer whose code-code passes the connection on, when it does not come
    /// straight from the caller.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through: Option<String>,
    /// When it connected, in milliseconds since 1970.
    pub since_ms: u64,
}

/// A caller a machine keeps out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blocked {
    #[serde(flatten)]
    pub caller: Caller,
    /// When it was blocked, in milliseconds since 1970.
    pub since_ms: u64,
}

/// Who connects to a machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Callers {
    /// The machine itself, as it says it is where it connects.
    pub own: Caller,
    /// The connections to it now, the first to connect first: a caller may have several,
    /// and its own UIs are among them.
    pub connected: Vec<Connected>,
    /// Those it keeps out.
    pub blocked: Vec<Blocked>,
}

impl Callers {
    /// Its parents: the other code-codes connected straight to it, each once, by its
    /// first connection.
    pub fn parents(&self) -> Vec<&Connected> {
        let mut parents: Vec<&Connected> = Vec::new();
        for connected in &self.connected {
            let listed = parents.iter().any(|parent| parent.caller.is(&connected.caller));
            if connected.through.is_none() && !listed && !connected.caller.is(&self.own) {
                parents.push(connected);
            }
        }
        parents
    }
}

/// What a machine's user does about a caller, named by its [`Caller::key`] or its computer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CallerChange {
    /// Have a parent take the machine out of those it added; it may add it again.
    Remove(String),
    /// Disconnect a caller, and keep it out from now on.
    Block(String),
    /// Let a blocked caller in again.
    Unblock(String),
}

/// Why a machine ended a caller's connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Dismissal {
    /// The caller is to take the machine out of those it added.
    Removed,
    /// The machine keeps the caller out.
    Blocked,
}

impl Dismissal {
    /// Why the connection to `machine` ended, for the caller's user.
    pub fn reason(self, machine: &str) -> String {
        match self {
            Self::Removed => format!("{machine} removed this machine from those connected to it"),
            Self::Blocked => format!("{machine} blocked the connection from this machine"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Caller, Callers, Connected};

    fn caller(computer: &str, identity: Option<&str>) -> Caller {
        Caller { identity: identity.map(str::to_string), ..Caller::named(computer) }
    }

    #[test]
    fn a_caller_is_told_by_its_identity_and_by_its_computer_without_one() {
        assert!(caller("me@old-name", Some("a")).is(&caller("me@new-name", Some("a"))));
        assert!(!caller("iPhone", Some("a")).is(&caller("iPhone", Some("b"))));
        assert!(caller("me@laptop", None).is(&caller("me@laptop", Some("a"))), "it was updated since");
        assert!(!caller("", None).is(&caller("", None)), "neither says who it is");
    }

    #[test]
    fn a_parent_is_another_code_code_connected_straight_to_the_machine() {
        let connected = |computer: &str, identity: &str, through: Option<&str>| Connected { caller: caller(computer, Some(identity)), through: through.map(str::to_string), since_ms: 0 };
        let connected = vec![
            connected("me@box", "box", None),
            connected("me@far", "far", Some("me@laptop")),
            connected("me@laptop", "laptop", None),
            connected("me@laptop", "laptop", None),
            connected("iPhone", "phone", None),
        ];
        let callers = Callers { own: caller("me@box", Some("box")), connected, blocked: Vec::new() };
        let parents: Vec<&str> = callers.parents().iter().map(|parent| parent.caller.computer.as_str()).collect();
        assert_eq!(parents, ["me@laptop", "iPhone"]);
    }
}
