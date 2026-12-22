//! How machines are named: a machine another machine added has the names of the machines it
//! is reached through before its own (`workpc/buildbox`).

/// What joins the names of the machines a machine is reached through to its own, in
/// the name of a machine another machine added (`workpc/buildbox`).
pub const THROUGH: char = '/';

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

/// The name of the machine that machine `through` added as `name`.
pub fn joined(through: &str, name: &str) -> String {
    format!("{through}{THROUGH}{name}")
}

/// Whether `machine` (`None` for this one) is `root` or reached through it.
pub fn is_under(machine: Option<&str>, root: Option<&str>) -> bool {
    root.is_none_or(|root| machine.is_some_and(|machine| is_within(machine, root)))
}

#[cfg(test)]
mod tests {
    use super::{is_within, joined, own_name, through_all};

    #[test]
    fn a_machine_holds_those_reached_through_it() {
        assert!(is_within("workpc", "workpc") && is_within("workpc/buildbox", "workpc") && is_within("workpc/a/b", "workpc"));
        assert!(!is_within("workpc2", "workpc") && !is_within("workpc", "workpc/buildbox"));
    }

    #[test]
    fn a_machines_name_says_what_it_is_reached_through() {
        assert_eq!(through_all("workpc/a/b").collect::<Vec<_>>(), ["workpc/a", "workpc"]);
        assert_eq!(through_all("workpc").count(), 0);
        assert_eq!(own_name("workpc/buildbox"), "buildbox");
        assert_eq!(own_name("workpc"), "workpc");
        assert_eq!(joined("workpc", "buildbox"), "workpc/buildbox");
    }
}
