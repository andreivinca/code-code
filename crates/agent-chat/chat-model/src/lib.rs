//! What every chat with coding agents knows, whatever draws it: whose threads it lists and
//! how it makes new ones, which are active and how they stand, what the user picked for
//! their agents, and what agents and their settings are called. The desktop's and the
//! phone's chat (`agent-chat-ui`) and the terminal's (`agent-chat-tui`) share it.

pub mod active;
pub mod artifacts;
pub mod asides;
pub mod background;
pub mod choice;
pub mod closing;
pub mod commands;
pub mod completion;
pub mod defaults;
pub mod items;
pub mod limits;
pub mod names;
pub mod outbox;
pub mod recall;
pub mod renaming;
pub mod reports;
pub mod scope;
pub mod spawned;
pub mod stats;
pub mod test_runs;
pub mod threads;
pub mod turns;
