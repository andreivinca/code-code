//! The threads an agent started, on branches under the one that started them.

use agent_chat_model::threads::{Family, families};
use loft_protocol::ThreadId;

/// `rows` as a list has them, each after the lines that lead to it from the thread that
/// started it; as they are when `searching`, which leaves some out. `ids` gives a row's
/// thread and the one that started it.
pub fn listed<T>(rows: Vec<T>, searching: bool, ids: impl Fn(&T) -> (&ThreadId, Option<&ThreadId>)) -> Vec<(String, T)> {
    if searching {
        return rows.into_iter().map(|row| (String::new(), row)).collect();
    }
    let mut drawn = Vec::new();
    for Family { row, children } in families(rows, ids) {
        drawn.push((String::new(), row));
        add(children, "", &mut drawn);
    }
    drawn
}

/// Add `families`, which hang from a row led to by the lines `over`.
fn add<T>(families: Vec<Family<T>>, over: &str, drawn: &mut Vec<(String, T)>) {
    let count = families.len();
    for (at, Family { row, children }) in families.into_iter().enumerate() {
        let (branch, below) = match at + 1 == count {
            true => ("╰ ", "  "),
            false => ("├ ", "│ "),
        };
        drawn.push((format!("{over}{branch}"), row));
        add(children, &format!("{over}{below}"), drawn);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows() -> Vec<(ThreadId, Option<ThreadId>)> {
        let id = |id: &str| ThreadId(id.into());
        vec![(id("a"), None), (id("b"), None), (id("a1"), Some(id("a"))), (id("a2"), Some(id("a"))), (id("a11"), Some(id("a1")))]
    }

    fn drawn(rows: Vec<(String, (ThreadId, Option<ThreadId>))>) -> Vec<String> {
        rows.into_iter().map(|(branch, (id, _))| format!("{branch}{id}")).collect()
    }

    #[test]
    fn lines_lead_to_the_threads_an_agent_started() {
        assert_eq!(drawn(listed(rows(), false, |row| (&row.0, row.1.as_ref()))), ["a", "├ a1", "│ ╰ a11", "╰ a2", "b"]);
        assert_eq!(drawn(listed(rows(), true, |row| (&row.0, row.1.as_ref()))), ["a", "b", "a1", "a2", "a11"]);
    }
}
