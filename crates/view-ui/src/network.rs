//! The network a window is part of, as a graph: the machines, the projects open on them, who
//! connects to whom, and the parents of a machine, to have them go or keep them out. The
//! desktop shows it in a popup, the phone on a screen.

mod graph;
mod layout;
mod view;

use anyhow::Result;
use code_code_core::plugin::remote::CallerChange;
use gpui_kit::{App, Pixels, Point, Task};

pub use graph::{Listed, Network, Project};
pub use view::NetworkGraph;

/// Where a graph has its machines from, and what remembers and changes what the user does in it.
pub trait NetworkSource: 'static {
    /// The network as it is now.
    fn network(&self, cx: &App) -> Network;

    /// Where the user put the circle `key`, when they did: a machine in the graph, a project
    /// from its machine.
    fn place(&self, key: &str, cx: &App) -> Option<Point<Pixels>>;

    /// Remember that the user has circles at `places`, each by its key.
    fn keep_places(&self, places: Vec<(String, Point<Pixels>)>, cx: &mut App);

    /// Have the machine listed as `machine` do what `change` says about one that connects to it.
    fn change(&self, machine: &str, change: CallerChange, cx: &mut App) -> Task<Result<()>>;
}

/// How many parents the graph of `network` shows.
pub fn parents(network: Network) -> usize {
    graph::Graph::of(network).machines.iter().filter(|machine| machine.is_parent()).count()
}

/// What a button that opens the graph says, with `parents` of them connected.
pub fn described(parents: usize) -> String {
    match parents {
        0 => "Network".to_string(),
        1 => "Network: 1 parent connected".to_string(),
        parents => format!("Network: {parents} parents connected"),
    }
}
