//! The controls a phone's screens share, the phone app's and the chat's
//! sheets alike, on gpui-kit. They take their colors from their callers, which
//! keep what they show and what tapping does. The layout helpers serve the
//! desktop's views as well.

mod controls;
mod rem_size;

pub use controls::*;
pub use rem_size::{WithRemSize, with_rem_size};
