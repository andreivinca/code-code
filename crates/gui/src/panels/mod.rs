//! Self-contained views a workspace hosts. Each owns its state, does its work in
//! the background and tells the workspace what the user chose through events.

pub mod branch_picker;
pub mod changes;
pub mod command_palette;
pub mod debug;
pub mod find_bar;
pub mod flow_palette;
pub mod implementations;
pub mod question_palette;
pub mod quick_open;
pub mod references;
pub mod search;
