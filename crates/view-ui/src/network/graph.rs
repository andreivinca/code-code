//! What the graph shows: each machine once, however many ways lead to it, with its projects,
//! and which machine connects to which.

use std::collections::HashMap;

use code_code_core::machine_name::added_by;
use code_code_core::plugin::remote::{Caller, Callers};

/// What a window knows of its network.
pub struct Network {
    /// The machine or phone the window is on.
    pub here: Listed,
    /// The machines it reaches, each after the one that added it.
    pub machines: Vec<Listed>,
}

/// A machine as a window lists it: the same one may be listed by several names.
pub struct Listed {
    /// Its name, after the machines it is reached through (`workpc/buildbox`).
    pub name: String,
    /// What people call it.
    pub label: String,
    pub connected: bool,
    /// Whether it said that it runs the tests of the machines that reach it.
    pub test_machine: bool,
    /// Who connects to it, once it said.
    pub callers: Option<Callers>,
    /// Who it is, by its computer alone while it does not say who connects to it.
    pub caller: Option<Caller>,
    pub projects: Vec<Project>,
}

/// A project of a machine: a small circle beside its machine's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
    /// What tells it from the others, the same each time it is listed.
    pub key: String,
    pub name: String,
}

/// The machines of a network, and the connections between them.
pub(super) struct Graph {
    /// The one the window is on first.
    pub machines: Vec<Machine>,
    pub links: Vec<Link>,
    /// Those whose connection is blocked, each with the index of the machine that blocks it.
    pub blocked: Vec<(usize, Caller)>,
}

/// A circle of the graph: a machine or a phone.
pub(super) struct Machine {
    /// What tells it from the others, the same each time the graph is made: the name it is
    /// listed by, for one that is.
    pub key: String,
    pub label: String,
    /// Who it is where it connects, once that is known.
    pub caller: Option<Caller>,
    pub connected: bool,
    pub test_machine: bool,
    /// The machines it is a parent of, by index, among those whose parents the graph is about.
    pub parent_of: Vec<usize>,
    /// The machines that block its connection to them, by index, among the same ones.
    pub blocked_by: Vec<usize>,
    /// The index of the machine that added it; `None` for the one the window is on, and for a
    /// parent that is not listed.
    pub added_by: Option<usize>,
    pub projects: Vec<Project>,
}

/// A connection between the machines at two indexes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Link {
    /// The machine that connects, then the one it connects to.
    pub ends: (usize, usize),
    /// Whether the second connects to the first too, and is as well connected.
    pub both_ways: bool,
    pub state: LinkState,
}

/// How a connection is; of several between two machines, the last one here is what shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum LinkState {
    /// Not there now: it says only that a machine added the other.
    NotConnected,
    /// The machine at one end refuses it.
    Blocked,
    Connected,
}

impl Machine {
    /// Whether it connects to a machine whose parents the graph is about.
    pub fn is_parent(&self) -> bool {
        !self.parent_of.is_empty()
    }

    pub fn is_phone(&self) -> bool {
        self.caller.as_ref().is_some_and(|caller| caller.phone)
    }

    fn of(listed: Listed, added_by: Option<usize>) -> Self {
        let Listed { name, label, connected, test_machine, caller, projects, .. } = listed;
        Self { key: name, label, caller, connected, test_machine, parent_of: Vec::new(), blocked_by: Vec::new(), added_by, projects }
    }

    /// The machine `caller`, which connects to one of the graph and is not listed.
    fn unlisted(caller: &Caller) -> Self {
        let label = match caller.computer.as_str() {
            "" => "unknown",
            computer => computer,
        };
        Self { key: format!("parent {}", caller.key()), label: label.to_string(), caller: Some(caller.clone()), connected: true, test_machine: false, parent_of: Vec::new(), blocked_by: Vec::new(), added_by: None, projects: Vec::new() }
    }
}

impl Graph {
    /// The graph of `network`, about the parents of the machine the window is on. Nothing
    /// connects to a phone: there it is about the parents of the machines added on it.
    pub fn of(network: Network) -> Self {
        let Network { mut here, machines: listed } = network;
        let mut connecting = Vec::from_iter(here.callers.take().map(|callers| (0, callers)));
        let mut indexes = HashMap::from([(here.name.clone(), 0)]);
        let mut graph = Self { machines: vec![Machine::of(here, None)], links: Vec::new(), blocked: Vec::new() };
        for mut machine in listed {
            let Some(&adder) = indexes.get(added_by(&machine.name)) else {
                continue;
            };
            let (name, connected, callers) = (machine.name.clone(), machine.connected, machine.callers.take());
            let index = graph.add_listed(machine, adder);
            graph.link(adder, index, match connected {
                true => LinkState::Connected,
                false => LinkState::NotConnected,
            });
            indexes.insert(name, index);
            connecting.extend(callers.map(|callers| (index, callers)));
        }
        let on_phone = graph.machines[0].is_phone();
        let (about, others): (Vec<_>, Vec<_>) = connecting.into_iter().partition(|(index, _)| match on_phone {
            true => graph.machines[*index].added_by == Some(0),
            false => *index == 0,
        });
        for (index, callers) in about {
            graph.add_parents(index, callers);
        }
        for (index, callers) in others {
            graph.link_callers(index, &callers);
        }
        graph
    }

    /// The index of `listed`, which the machine at `adder` added: the one it already has in the
    /// graph when another name led to it.
    fn add_listed(&mut self, listed: Listed, adder: usize) -> usize {
        let same = self.machines.iter().position(|machine| machine.caller.as_ref().zip(listed.caller.as_ref()).is_some_and(|(known, listed)| is_certainly(known, listed)));
        let Some(index) = same else {
            self.machines.push(Machine::of(listed, Some(adder)));
            return self.machines.len() - 1;
        };
        let known = &mut self.machines[index];
        known.connected |= listed.connected;
        known.test_machine |= listed.test_machine;
        if known.projects.is_empty() {
            known.projects = listed.projects;
        }
        index
    }

    /// Mark the parents among `callers`, those of the machine at `index`, and those whose
    /// connection it blocks, adding the ones not listed.
    fn add_parents(&mut self, index: usize, callers: Callers) {
        for parent in callers.parents() {
            let at = self.index_or_added(&parent.caller);
            self.link(at, index, LinkState::Connected);
            if at != 0 && !self.machines[at].parent_of.contains(&index) {
                self.machines[at].connected = true;
                self.machines[at].parent_of.push(index);
            }
        }
        for blocked in callers.blocked {
            let at = self.index_or_added(&blocked.caller);
            self.link(at, index, LinkState::Blocked);
            self.machines[at].blocked_by.push(index);
            self.blocked.push((index, blocked.caller));
        }
    }

    /// The index of `caller`, added when no machine of the graph is it.
    fn index_or_added(&mut self, caller: &Caller) -> usize {
        self.index_of(caller).unwrap_or_else(|| {
            self.machines.push(Machine::unlisted(caller));
            self.machines.len() - 1
        })
    }

    /// Link the machine at `index` to those of the graph that connect straight to it, among
    /// its `callers`.
    fn link_callers(&mut self, index: usize, callers: &Callers) {
        for parent in callers.parents() {
            if let Some(caller) = self.index_of(&parent.caller) {
                self.link(caller, index, LinkState::Connected);
            }
        }
    }

    fn index_of(&self, caller: &Caller) -> Option<usize> {
        self.machines.iter().position(|machine| machine.caller.as_ref().is_some_and(|known| known.is(caller)))
    }

    /// Link the machine at `from` to the one at `to`, which it connects to, unless they are
    /// linked; the link is as the last of their connections in the order of [`LinkState`], and
    /// goes the way of that one.
    fn link(&mut self, from: usize, to: usize, state: LinkState) {
        if from == to {
            return;
        }
        match self.links.iter_mut().find(|link| link.ends == (from, to) || link.ends == (to, from)) {
            Some(link) if link.state < state => *link = Link { ends: (from, to), both_ways: false, state },
            Some(link) => link.both_ways |= link.state == state && link.ends != (from, to),
            None => self.links.push(Link { ends: (from, to), both_ways: false, state }),
        }
    }
}

/// Whether both are one code-code for certain: two machines may have the same name.
fn is_certainly(one: &Caller, other: &Caller) -> bool {
    one.identity.is_some() && one.identity == other.identity
}

#[cfg(test)]
mod tests {
    use code_code_core::plugin::remote::{Blocked, Caller, Callers, Connected};

    use super::LinkState::{Blocked as Refused, Connected as Linked, NotConnected};
    use super::{Graph, Link, LinkState, Listed, Network, Project};

    fn caller(name: &str) -> Caller {
        Caller { identity: Some(format!("id of {name}")), ..Caller::named(name) }
    }

    /// Who connects to `own`: each by its name, and by the computer that passes it on.
    fn callers(own: &str, connected: &[(&str, Option<&str>)]) -> Callers {
        let connected = connected.iter().map(|(name, through)| Connected { caller: caller(name), through: through.map(str::to_string), since_ms: 0 }).collect();
        Callers { own: caller(own), connected, blocked: Vec::new() }
    }

    /// The machine `computer`, listed as `name`, to which `connected` connect.
    fn online(name: &str, computer: &str, connected: &[(&str, Option<&str>)]) -> Listed {
        let projects = vec![Project { key: format!("{name}:/app"), name: "app".to_string() }];
        Listed { name: name.to_string(), label: computer.to_string(), connected: true, test_machine: false, callers: Some(callers(computer, connected)), caller: Some(caller(computer)), projects }
    }

    /// The graph of a window on `here`, which reaches `machines`.
    fn graph(here: Callers, machines: Vec<Listed>) -> Graph {
        let here = Listed { caller: Some(here.own.clone()), callers: Some(here), connected: true, ..offline("") };
        Graph::of(Network { here, machines })
    }

    fn parents(graph: &Graph) -> Vec<&str> {
        graph.machines.iter().filter(|machine| machine.is_parent()).map(|machine| machine.label.as_str()).collect()
    }

    fn offline(name: &str) -> Listed {
        Listed { name: name.to_string(), label: name.to_string(), connected: false, test_machine: false, callers: None, caller: None, projects: Vec::new() }
    }

    /// The links of `graph` by the labels of their ends, this machine's being `here`.
    fn links(graph: &Graph) -> Vec<(String, String, LinkState)> {
        let label = |index: usize| match index {
            0 => "here".to_string(),
            index => graph.machines[index].label.clone(),
        };
        graph.links.iter().map(|Link { ends: (from, to), state, .. }| (label(*from), label(*to), *state)).collect()
    }

    fn link(from: &str, to: &str, state: LinkState) -> (String, String, LinkState) {
        (from.to_string(), to.to_string(), state)
    }

    #[test]
    fn a_parent_is_linked_to_this_machine_and_to_those_it_connects_to_itself() {
        let here = callers("box", &[("laptop", None), ("box", None), ("phone", None), ("laptop", None)]);
        let workpc = online("workpc", "workpc", &[("box", None), ("laptop", None), ("phone", Some("box"))]);
        let graph = graph(here, vec![workpc, offline("workpc/nas")]);
        assert_eq!(parents(&graph), ["laptop", "phone"]);
        assert_eq!(
            links(&graph),
            [
                link("here", "workpc", Linked),
                link("workpc", "workpc/nas", NotConnected),
                link("laptop", "here", Linked),
                link("phone", "here", Linked),
                link("laptop", "workpc", Linked),
            ]
        );
    }

    #[test]
    fn a_machine_reached_by_several_ways_is_there_once() {
        let here = callers("box", &[("workpc", None)]);
        let listed = vec![
            online("workpc", "workpc", &[("box", None)]),
            online("buildbox", "buildbox", &[("box", None), ("workpc", None)]),
            online("workpc/buildbox", "buildbox", &[("box", None), ("workpc", None)]),
            online("workpc/box", "box", &[("workpc", None)]),
        ];
        let graph = graph(here, listed);
        let keys: Vec<_> = graph.machines.iter().map(|machine| (machine.key.as_str(), machine.is_parent(), machine.projects.len())).collect();
        assert_eq!(keys, [("", false, 1), ("workpc", true, 1), ("buildbox", false, 1)]);
        assert_eq!(links(&graph), [link("here", "workpc", Linked), link("here", "buildbox", Linked), link("workpc", "buildbox", Linked)]);
    }

    #[test]
    fn a_link_goes_from_the_one_that_connects_or_both_ways() {
        let mut graph = Graph { machines: Vec::new(), links: Vec::new(), blocked: Vec::new() };
        let mut linked = |from, to, state| {
            graph.link(from, to, state);
            (graph.links[0].ends, graph.links[0].both_ways)
        };
        assert_eq!(linked(0, 1, NotConnected), ((0, 1), false));
        assert_eq!(linked(1, 0, Linked), ((1, 0), false), "only one of them is connected");
        assert_eq!(linked(1, 0, Linked), ((1, 0), false));
        assert_eq!(linked(0, 1, Linked), ((1, 0), true));
        assert_eq!(linked(0, 1, Refused), ((1, 0), true), "one that is connected shows before one that is blocked");
    }

    #[test]
    fn two_machines_of_one_name_are_two_until_they_say_who_they_are() {
        let unsure = |name: &str| Listed { caller: Some(Caller::named("root@debian")), connected: true, ..offline(name) };
        let graph = graph(callers("box", &[]), vec![unsure("10.0.0.1"), unsure("10.0.0.2")]);
        assert_eq!(graph.machines.len(), 3);
    }

    #[test]
    fn one_whose_connection_is_blocked_is_no_parent_and_keeps_its_other_connections() {
        let here = Callers { blocked: vec![Blocked { caller: caller("laptop"), since_ms: 0 }], ..callers("box", &[]) };
        let graph = graph(here, vec![online("workpc", "workpc", &[("box", None), ("laptop", None)])]);
        assert!(parents(&graph).is_empty());
        assert_eq!(links(&graph), [link("here", "workpc", Linked), link("laptop", "here", Refused), link("laptop", "workpc", Linked)]);
        assert_eq!(graph.blocked, [(0, caller("laptop"))]);
    }

    #[test]
    fn on_a_phone_the_parents_are_those_of_the_machines_added_on_it() {
        let phone = Listed { caller: Some(Caller { phone: true, ..caller("phone") }), connected: true, ..offline("") };
        let machines = vec![
            online("box", "box", &[("phone", None), ("laptop", None), ("workpc", None)]),
            online("nas", "nas", &[("phone", None), ("laptop", None)]),
            online("box/buildbox", "buildbox", &[("phone", Some("box")), ("box", None), ("stranger", None)]),
            online("workpc", "workpc", &[("phone", None)]),
        ];
        let graph = Graph::of(Network { here: phone, machines });
        assert_eq!(parents(&graph), ["workpc", "laptop"]);
        let laptop = graph.machines.iter().find(|machine| machine.label == "laptop").unwrap();
        assert_eq!(laptop.parent_of.iter().map(|&index| graph.machines[index].label.as_str()).collect::<Vec<_>>(), ["box", "nas"]);
        assert!(!graph.machines.iter().any(|machine| machine.label == "stranger"));
    }
}
