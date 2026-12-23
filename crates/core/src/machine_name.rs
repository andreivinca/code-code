//! How machines are named: a machine another machine added has the names of the machines it
//! is reached through before its own (`workpc/buildbox`).

/// What joins the names of the machines a machine is reached through to its own, in
/// the name of a machine another machine added (`workpc/buildbox`).
pub const THROUGH: char = '/';

/// The name, as [`RemoteMachine::name`](crate::plugin::remote::RemoteMachine::name) gives it,
/// of this machine itself: a UI shows what this machine's engine runs in a process of its own
/// ([`crate::plugin::remote::Core`]).
pub const HERE: &str = "";

/// The machine `name` is, as the list of projects names it: `None` for this one.
pub fn elsewhere(name: String) -> Option<String> {
    Some(name).filter(|name| name != HERE)
}

/// What people are told machine `name` is.
pub fn label(name: &str) -> &str {
    match name {
        HERE => "this machine",
        name => name,
    }
}

/// The machine that added machine `name`, when another one did; `None` for one added here.
pub fn reached_through(name: &str) -> Option<&str> {
    name.rsplit_once(THROUGH).map(|(through, _)| through)
}

/// The machines machine `name` is reached through, the nearest first; none for one added here.
pub fn through_all(name: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(reached_through(name), |through| reached_through(through))
}

/// Whether machine `name` is `machine`, or reached through it.
pub fn is_within(name: &str, machine: &str) -> bool {
    name == machine || name.strip_prefix(machine).is_some_and(|rest| rest.starts_with(THROUGH))
}

/// The name machine `name` has where it was added, without the machines it is reached through.
pub fn own_name(name: &str) -> &str {
    name.rsplit(THROUGH).next().unwrap_or(name)
}

/// The machine added here that machine `name` is, or is reached through.
pub fn added_here(name: &str) -> &str {
    name.split(THROUGH).next().unwrap_or(name)
}

/// The name of the machine that machine `through` added as `name`; one this machine added
/// is reached through none.
pub fn joined(through: &str, name: &str) -> String {
    match through {
        HERE => name.to_string(),
        through => format!("{through}{THROUGH}{name}"),
    }
}

/// The machine that added machine `name`: this one ([`HERE`]) unless it is reached through another.
pub fn added_by(name: &str) -> &str {
    reached_through(name).unwrap_or(HERE)
}

/// The name machine `name` has once `machine` is named `to`: another one when it is
/// `machine` or reached through it.
pub fn renamed(name: &str, machine: &str, to: &str) -> String {
    match is_within(name, machine) {
        true => format!("{to}{}", &name[machine.len()..]),
        false => name.to_string(),
    }
}

/// Whether `machine` (`None` for this one) is `root` or reached through it.
pub fn is_under(machine: Option<&str>, root: Option<&str>) -> bool {
    root.is_none_or(|root| machine.is_some_and(|machine| is_within(machine, root)))
}

#[cfg(test)]
mod tests {
    use super::{HERE, added_by, added_here, elsewhere, is_within, joined, own_name, renamed, through_all};

    #[test]
    fn a_machine_holds_those_reached_through_it() {
        assert!(is_within("workpc", "workpc") && is_within("workpc/buildbox", "workpc") && is_within("workpc/a/b", "workpc"));
        assert!(!is_within("workpc2", "workpc") && !is_within("workpc", "workpc/buildbox"));
    }

    #[test]
    fn renaming_a_machine_renames_those_reached_through_it() {
        assert_eq!(renamed("workpc", "workpc", "10.0.0.2"), "10.0.0.2");
        assert_eq!(renamed("workpc/a/b", "workpc", "10.0.0.2"), "10.0.0.2/a/b");
        assert_eq!(renamed("workpc2", "workpc", "10.0.0.2"), "workpc2");
    }

    #[test]
    fn a_machines_name_says_what_it_is_reached_through() {
        assert_eq!(through_all("workpc/a/b").collect::<Vec<_>>(), ["workpc/a", "workpc"]);
        assert_eq!(through_all("workpc").count(), 0);
        assert_eq!(added_here("workpc/a/b"), "workpc");
        assert_eq!(added_here("workpc"), "workpc");
        assert_eq!(own_name("workpc/buildbox"), "buildbox");
        assert_eq!(own_name("workpc"), "workpc");
        assert_eq!(joined("workpc", "buildbox"), "workpc/buildbox");
    }

    #[test]
    fn what_this_machine_added_is_reached_through_none() {
        assert_eq!(joined(HERE, "workpc"), "workpc");
        assert_eq!((added_by("workpc"), added_by("workpc/buildbox")), (HERE, "workpc"));
        assert_eq!((elsewhere(HERE.into()), elsewhere("workpc".into())), (None, Some("workpc".into())));
    }
}
