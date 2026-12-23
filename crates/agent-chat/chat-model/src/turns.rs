//! A thread has at most one foreground turn. Older hosts could lose the
//! closing transaction when the disk filled up, leaving a running turn
//! behind even after later turns finished.
use loft_client::model::ThreadModel;
use loft_protocol::{Item, ItemStatus, RequestStatus, ThreadStatus, TurnId, TurnStatus};

use crate::items::in_background;

fn foreground(item: &Item) -> bool {
    item.parent_id.is_none() && !in_background(item)
}

/// Older pages can bring in steps of a turn already reconciled on the first page.
pub fn reconcile_page(model: &ThreadModel, items: &mut [Item]) {
    for item in items {
        if item.status == ItemStatus::InProgress && foreground(item)
            && model.turns.iter().any(|turn| item.turn_id.as_ref() == Some(&turn.id) && turn.status == TurnStatus::Interrupted)
        {
            item.status = ItemStatus::Failed;
        }
    }
}

/// Trust an idle status only on snapshots and thread updates. A TurnStarted
/// event precedes the corresponding update of the thread itself.
pub fn reconcile(model: &mut ThreadModel, check_idle: bool, absent: Option<&TurnId>) {
    let Some(last) = model.last_turn() else {
        return;
    };
    let latest = last.ordinal;
    let idle = check_idle && matches!(model.thread.status, ThreadStatus::Idle | ThreadStatus::Error | ThreadStatus::Archived);
    for turn in &mut model.turns {
        if turn.status != TurnStatus::Running
            || (turn.ordinal == latest && !idle && absent != Some(&turn.id))
        {
            continue;
        }
        turn.status = TurnStatus::Interrupted;
        let mut end = turn.started_at_ms;
        for item in model.items.iter_mut().filter(|item| item.turn_id.as_ref() == Some(&turn.id)) {
            if !foreground(item) {
                continue;
            }
            end = end.max(item.updated_at_ms);
            if item.status == ItemStatus::InProgress {
                item.status = ItemStatus::Failed;
            }
        }
        turn.ended_at_ms = Some(end);
        for request in &mut model.requests {
            if request.turn_id.as_ref() == Some(&turn.id) && request.status == RequestStatus::Open {
                request.status = RequestStatus::Expired;
            }
        }
        if turn.ordinal == latest && !idle {
            model.thread.status = ThreadStatus::Idle;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use loft_protocol::{ItemBody, ItemId, Snapshot, ThreadId, Turn};
    use serde_json::json;

    fn turn(ordinal: u32) -> Turn {
        serde_json::from_value(json!({
            "id": ordinal.to_string(), "thread_id": "t", "ordinal": ordinal,
            "status": "running", "started_at_ms": 100 * ordinal,
        })).unwrap()
    }

    fn conversation() -> ThreadModel {
        let thread = serde_json::from_value(json!({
            "id": "t", "project_id": "p", "title": "test", "harness": "codex", "cwd": "/src",
            "status": "running", "created_at_ms": 0, "updated_at_ms": 101,
        })).unwrap();
        let first = turn(1);
        let item = Item {
            id: ItemId::new(), thread_id: ThreadId("t".into()), turn_id: Some(first.id.clone()),
            ordinal: 1, status: ItemStatus::InProgress, body: ItemBody::AssistantMessage { text: "partial".into() },
            updated_at_ms: 115, started_at_ms: Some(111), parent_id: None,
        };
        ThreadModel::from_snapshot(Snapshot::Thread {
            seq: 1, thread, turns: vec![first], items: vec![item], requests: vec![], queue: vec![], older: false, outline: vec![],
        }).unwrap()
    }

    #[test]
    fn a_completed_reply_after_a_lost_finish_leaves_nothing_running() {
        let mut model = conversation();
        model.thread.status = ThreadStatus::Idle;
        model.turns.push(Turn { status: TurnStatus::Completed, ..turn(2) });
        reconcile(&mut model, true, None);
        assert!(model.running_turn().is_none());
        assert_eq!(model.turns[0].status, TurnStatus::Interrupted);
        assert_eq!(model.turns[0].ended_at_ms, Some(115));
        assert_eq!(model.turns[1].status, TurnStatus::Completed);
        assert_eq!(model.items[0].status, ItemStatus::Failed);
        let mut page = [Item { status: ItemStatus::InProgress, ..model.items[0].clone() }];
        reconcile_page(&model, &mut page);
        assert_eq!(page[0].status, ItemStatus::Failed);
    }

    #[test]
    fn the_host_can_confirm_the_last_turn_is_gone_after_a_reconnect() {
        let mut model = conversation();
        let id = model.turns[0].id.clone();
        reconcile(&mut model, true, None);
        assert!(model.running_turn().is_some());
        reconcile(&mut model, false, Some(&id));
        assert_eq!(model.thread.status, ThreadStatus::Idle);
        assert!(model.running_turn().is_none());
        let mut resent = conversation();
        reconcile(&mut resent, true, Some(&id));
        assert!(resent.running_turn().is_none());
    }

    #[test]
    fn a_new_turn_survives_an_older_stop_and_the_gap_before_the_thread_update() {
        let mut model = conversation();
        let previous = model.turns[0].id.clone();
        model.thread.status = ThreadStatus::Idle;
        model.turns.push(turn(2));
        reconcile(&mut model, false, Some(&previous));
        assert_eq!(model.running_turn().unwrap().ordinal, 2);
        model.thread.status = ThreadStatus::WaitingApproval;
        reconcile(&mut model, true, Some(&previous));
        assert_eq!(model.running_turn().unwrap().ordinal, 2);
        model.thread.status = ThreadStatus::Idle;
        reconcile(&mut model, true, None);
        assert!(model.running_turn().is_none());
    }
}
