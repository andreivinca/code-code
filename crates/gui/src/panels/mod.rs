//! Self-contained views a workspace hosts. Each owns its state, does its work in
//! the background and tells the workspace what the user chose through events.

pub mod changes;
pub mod debug;
pub mod find_bar;
pub mod plugin_view;
pub mod search;
