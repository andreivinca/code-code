//! What a list of threads says of each.

use std::collections::HashMap;
use std::iter::successors;

use loft_protocol::{ForkKind, Thread, ThreadId, ThreadStatus};

/// The title a thread's row shows: an unsent draft names a new thread until it has a
/// real title.
pub fn row_title(thread: &Thread) -> &str {
    match thread.draft_text() {
        Some(draft) if !thread.is_started() && thread.title == "New thread" => {
            draft.lines().next().unwrap_or(draft).trim()
        }
        _ => &thread.title,
    }
}

/// Whether a list of a chat's threads shows `thread`: one worked in, or with a draft, that no
/// other thread started.
pub fn in_history(thread: &Thread) -> bool {
    thread.status != ThreadStatus::Archived && thread.parent.is_none() && (thread.is_started() || thread.draft_text().is_some())
}

/// Whether a list that puts threads under the one that started them shows `thread`: those of
/// [`in_history`], and one another thread started while it is `active`.
pub fn in_tree(thread: &Thread, active: bool) -> bool {
    in_history(thread) || (active && thread.parent.is_some() && thread.status != ThreadStatus::Archived)
}

/// The thread `thread` was started from: by its agent, by the user for their side
/// questions about it, or for its test runs.
pub fn started_by(thread: &Thread) -> Option<&ThreadId> {
    thread.parent.as_ref().filter(|parent| parent.kind == ForkKind::Spawned || parent.aside || thread.tests.is_some()).map(|parent| &parent.thread_id)
}

/// Those of `threads` started from `parent`, closed or not, in the order they were.
pub fn started_threads<'a>(threads: impl Iterator<Item = &'a Thread>, parent: &ThreadId) -> Vec<&'a Thread> {
    let mut started: Vec<_> = threads.filter(|thread| thread.status != ThreadStatus::Archived && started_by(thread) == Some(parent)).collect();
    started.sort_by_key(|thread| thread.created_at_ms);
    started
}

/// A row of a list of threads, with the rows of the threads its agent started.
#[derive(Debug, PartialEq, Eq)]
pub struct Family<T> {
    pub row: T,
    pub children: Vec<Family<T>>,
}

impl<T> Family<T> {
    /// Its rows from the top down.
    fn into_rows(self) -> Vec<T> {
        let below = self.children.into_iter().flat_map(Family::into_rows);
        std::iter::once(self.row).chain(below).collect()
    }

    /// Add its rows to close as idle to `closing`; whether that is all of them.
    fn close_as_idle(self, is_idle: &impl Fn(&T) -> bool, closing: &mut Vec<T>) -> bool {
        let mut closes = is_idle(&self.row);
        for child in self.children {
            closes &= child.close_as_idle(is_idle, closing);
        }
        if closes {
            closing.push(self.row);
        }
        closes
    }
}

/// `rows` from the top down as their [`families`] are drawn.
pub fn in_family_order<T>(rows: Vec<T>, ids: impl Fn(&T) -> (&ThreadId, Option<&ThreadId>)) -> Vec<T> {
    families(rows, ids).into_iter().flat_map(Family::into_rows).collect()
}

/// Those of `rows`, all the active threads, to close as idle: the ones `is_idle` says are,
/// unless one under them is not, which would close with them. Each comes after those under
/// it.
pub fn closing_as_idle<T>(rows: Vec<T>, ids: impl Fn(&T) -> (&ThreadId, Option<&ThreadId>), is_idle: impl Fn(&T) -> bool) -> Vec<T> {
    let mut closing = Vec::new();
    for family in families(rows, ids) {
        family.close_as_idle(&is_idle, &mut closing);
    }
    closing
}

/// `rows` with each under the row of the thread that started it, when that one is listed.
/// `ids` gives a row's thread and the one that started it. A family stands where the first
/// of its rows did, and the rows under one keep their order.
pub fn families<T>(rows: Vec<T>, ids: impl Fn(&T) -> (&ThreadId, Option<&ThreadId>)) -> Vec<Family<T>> {
    let places: HashMap<_, _> = rows.iter().enumerate().map(|(ix, row)| (ids(row).0, ix)).collect();
    let parents: Vec<Option<usize>> = rows.iter().map(|row| places.get(ids(row).1?).copied()).collect();
    let mut children = vec![Vec::new(); rows.len()];
    for (ix, parent) in parents.iter().enumerate() {
        if let Some(parent) = parent {
            children[*parent].push(ix);
        }
    }
    let mut rows: Vec<_> = rows.into_iter().map(Some).collect();
    let mut families = Vec::new();
    for ix in 0..rows.len() {
        // Bounded, should a host ever say that two threads started each other.
        let first = successors(Some(ix), |ix| parents[*ix]).take(parents.len()).last().unwrap_or(ix);
        families.extend(family(first, &mut rows, &children));
    }
    families
}

/// The family of the row at `ix`, taken out of `rows`; `None` when it was taken before.
fn family<T>(ix: usize, rows: &mut [Option<T>], children: &[Vec<usize>]) -> Option<Family<T>> {
    let row = rows[ix].take()?;
    let children = children[ix].iter().filter_map(|child| family(*child, rows, children)).collect();
    Some(Family { row, children })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The families of `rows`, each a thread and the one that started it, as `a(b(c),d)`.
    fn drawn(rows: &[(&str, Option<&str>)]) -> String {
        fn draw(families: &[Family<(ThreadId, Option<ThreadId>)>]) -> String {
            let drawn: Vec<_> = families.iter().map(|family| match family.children.is_empty() {
                true => family.row.0.0.clone(),
                false => format!("{}({})", family.row.0.0, draw(&family.children)),
            }).collect();
            drawn.join(",")
        }
        let rows = rows.iter().map(|(id, parent)| (ThreadId((*id).into()), parent.map(|parent| ThreadId(parent.into())))).collect();
        draw(&families(rows, |row: &(ThreadId, Option<ThreadId>)| (&row.0, row.1.as_ref())))
    }

    #[test]
    fn a_thread_is_under_the_one_that_started_it_wherever_it_came() {
        assert_eq!(drawn(&[("a", None), ("b", None), ("c", Some("a")), ("d", Some("a"))]), "a(c,d),b");
        assert_eq!(drawn(&[("grandchild", Some("child")), ("b", None), ("a", None), ("child", Some("a"))]), "a(child(grandchild)),b");
    }

    #[test]
    fn the_family_order_is_the_one_drawn() {
        let rows = [("grandchild", Some("child")), ("b", None), ("a", None), ("child", Some("a"))];
        let ordered = in_family_order(rows.map(|(id, parent)| (ThreadId(id.into()), parent.map(|parent| ThreadId(parent.into())))).to_vec(), |row| (&row.0, row.1.as_ref()));
        assert_eq!(ordered.iter().map(|row| row.0.0.as_str()).collect::<Vec<_>>(), ["a", "child", "grandchild", "b"]);
    }

    #[test]
    fn a_thread_is_not_closed_as_idle_over_one_under_it_that_is_not() {
        let rows = [("a", None), ("shown", Some("a")), ("beside", Some("a")), ("b", None), ("child", Some("b"))];
        let rows = rows.map(|(id, parent)| (ThreadId(id.into()), parent.map(|parent| ThreadId(parent.into())))).to_vec();
        let closing = closing_as_idle(rows, |row| (&row.0, row.1.as_ref()), |row| row.0.0 != "shown");
        assert_eq!(closing.iter().map(|row| row.0.0.as_str()).collect::<Vec<_>>(), ["beside", "child", "b"]);
    }

    #[test]
    fn a_thread_whose_parent_is_not_listed_stands_alone() {
        assert_eq!(drawn(&[("a", None), ("b", Some("closed"))]), "a,b");
    }

    #[test]
    fn threads_said_to_have_started_each_other_are_all_listed() {
        assert_eq!(drawn(&[("a", Some("b")), ("b", Some("a"))]), "b(a)");
    }
}
