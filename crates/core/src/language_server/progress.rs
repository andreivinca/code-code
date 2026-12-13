//! The work a language server reports while it does it (`$/progress`): loading a
//! project, indexing its code. Until it ends, the server's answers may miss symbols.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One piece of work a language server is doing, as it last reported it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Work {
    /// What the work is (`Indexing`).
    pub title: String,
    /// Where it is (`12/30 (serde)`), when the server says.
    pub message: Option<String>,
    /// How much of it is done, out of 100, when the server says.
    pub percentage: Option<u32>,
}

/// The work a language server has begun and not ended, oldest first, each under
/// the token the server names it by.
#[derive(Default)]
pub struct WorkInProgress(Vec<(Value, Work)>);

impl WorkInProgress {
    /// Take the `params` of a `$/progress` notification: work begins, moves on or ends.
    pub fn report(&mut self, params: &Value) {
        let (token, value) = (&params["token"], &params["value"]);
        let message = value["message"].as_str().map(str::to_string);
        let percentage = value["percentage"].as_u64().map(|done| done.min(100) as u32);
        let known = self.0.iter().position(|(t, _)| t == token);
        match (value["kind"].as_str(), known) {
            (Some("begin"), known) => {
                let work = Work { title: value["title"].as_str().unwrap_or_default().to_string(), message, percentage };
                match known {
                    Some(ix) => self.0[ix].1 = work,
                    None => self.0.push((token.clone(), work)),
                }
            }
            (Some("report"), Some(ix)) => {
                let work = &mut self.0[ix].1;
                work.message = message.or(work.message.take());
                work.percentage = percentage.or(work.percentage);
            }
            (Some("end"), Some(ix)) => {
                self.0.remove(ix);
            }
            _ => {}
        }
    }

    /// The work to show: the one begun first that has not ended.
    pub fn first(&self) -> Option<&Work> {
        self.0.first().map(|(_, work)| work)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::WorkInProgress;

    #[test]
    fn work_begins_moves_on_and_ends() {
        let mut work = WorkInProgress::default();
        work.report(&json!({ "token": "rustAnalyzer/Indexing", "value": { "kind": "begin", "title": "Indexing", "percentage": 0 } }));
        work.report(&json!({ "token": 7, "value": { "kind": "begin", "title": "Building" } }));
        work.report(&json!({ "token": "rustAnalyzer/Indexing", "value": { "kind": "report", "message": "3/9 (serde)", "percentage": 33 } }));
        let first = work.first().unwrap();
        assert_eq!((first.title.as_str(), first.message.as_deref(), first.percentage), ("Indexing", Some("3/9 (serde)"), Some(33)));
        work.report(&json!({ "token": "rustAnalyzer/Indexing", "value": { "kind": "end" } }));
        assert_eq!(work.first().unwrap().title, "Building");
        work.report(&json!({ "token": 7, "value": { "kind": "end" } }));
        assert!(work.is_empty());
    }

    #[test]
    fn a_report_of_work_that_never_began_is_dropped() {
        let mut work = WorkInProgress::default();
        work.report(&json!({ "token": 1, "value": { "kind": "report", "percentage": 50 } }));
        assert!(work.is_empty());
    }
}
