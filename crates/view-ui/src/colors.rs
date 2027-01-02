//! The colors the views share with the window around them, each with a meaning of its own.

/// The accent of the desktop: the app's name, the selection border, solutions and projects.
pub const ACCENT: u32 = 0x8f7fe5;
/// Something failed or ends things: Stop, a failed process, a merge conflict.
pub const ERROR: u32 = 0xe51400;
/// Something runs: the Start button, a live terminal, a running project.
pub const RUNNING: u32 = 0x4ec94e;
/// Folders in the trees.
pub const FOLDER: u32 = 0xdcb67a;
/// Modified files, and the tabs that show their changes.
pub const MODIFIED: u32 = 0xe2c08d;
/// Files in the trees whose kind has no color of its own.
pub const FILE: u32 = 0xc5c5c5;
/// Files git sees as new: added, or not tracked yet.
pub const ADDED: u32 = 0x73c991;
/// Files git sees as deleted.
pub const DELETED: u32 = 0xc74e39;
/// Files git sees as renamed.
pub const RENAMED: u32 = 0x6fa8dc;
/// Machines that run the tests of others, and the copies they run them on.
pub const TEST_MACHINE: u32 = 0x5fb56a;
