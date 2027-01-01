//! How a code-code keeps the machines it added, which another one asks it to change
//! ([`Request::ChangeMachines`](crate::Request::ChangeMachines)).

use code_code_core::plugin::remote::MachineChange;
use serde::{Deserialize, Serialize};
use serde_json::json;

/// The kind of the remote plugin that adds other code-codes, which its machines are filed under.
pub const PLUGIN: &str = "code-code";

/// What is saved of a machine.
#[derive(Serialize, Deserialize)]
pub struct SavedMachine {
    #[serde(rename = "host")]
    pub machine: String,
    /// Where code-code is on the machine, when it is not on the `PATH` there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
}

/// The change that has the machine added as `was` reached at `to` from now on, its code-code
/// being at `program`, or where it was known to be for `None`.
pub fn edited(was: &str, to: &str, program: Option<String>) -> MachineChange {
    let saved = SavedMachine { machine: to.to_string(), program };
    MachineChange::Edit { was: was.to_string(), plugin: PLUGIN.to_string(), saved: json!(saved) }
}
