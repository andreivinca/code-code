//! Self-contained views a workspace hosts. Each owns its state, does its work in
//! the background and tells the workspace what the user chose through events.

pub mod changes;
pub mod debug;
pub mod find_bar;
pub mod plugin_view;
pub mod search;

/// Which of `count` matches comes after the `current` one (before it, not `forward`), going
/// round at the ends; from none, the first (the last). `None` when there are none.
fn next_match(current: Option<usize>, count: usize, forward: bool) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match (current, forward) {
        (None, true) => 0,
        (None, false) => last,
        (Some(current), true) => (current + 1) % count,
        (Some(current), false) => (current + last) % count,
    })
}
