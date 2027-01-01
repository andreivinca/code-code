use loft_protocol::{ItemId, QueuedMessage};
use serde_json::json;

use super::*;

fn thread(id: &str) -> Thread {
    serde_json::from_value(json!({
        "id": id, "project_id": "p", "title": id, "harness": "claude", "cwd": "/src",
        "model": null, "permission_mode": null, "native_session_id": null,
        "status": "idle", "created_at_ms": 0, "updated_at_ms": 0, "workspace_revision": 1,
    }))
    .unwrap()
}

fn write(outbox: &Outbox, thread: &Thread, text: &str) -> MessageId {
    outbox.write(&thread.id, Some(thread), false, text.into(), Vec::new(), Delivery::NextTurn)
}

fn cut() -> ErrorBody {
    ErrorBody::new(ErrorCode::Internal, "disconnected from agentloftd")
}

fn too_old() -> ErrorBody {
    ErrorBody::new(ErrorCode::Unsupported, "this host is too old for deliver_message")
}

fn standings(outbox: &Outbox, thread: &Thread) -> Vec<Standing> {
    outbox.of(&thread.id).iter().map(Unsent::standing).collect()
}

fn text_of(request: &Request) -> &str {
    match request {
        Request::DeliverMessage { text, .. } | Request::SendMessage { text, .. } | Request::SendMessageAt { text, .. } | Request::Enqueue { text, .. } | Request::Steer { text, .. } => text,
        other => panic!("{other:?} sends no message"),
    }
}

fn queued(id: &MessageId) -> Event {
    let message = QueuedMessage { id: 1, text: "one".into(), attachments: Vec::new(), queued_at_ms: 0, message_id: Some(id.clone()) };
    Event::QueueUpdated { thread_id: ThreadId("t".into()), queue: vec![message] }
}

#[test]
fn a_message_goes_through_its_checks() {
    let (outbox, thread) = (Outbox::default(), thread("t"));
    let id = write(&outbox, &thread, "one");
    assert_eq!(standings(&outbox, &thread), [Standing::Waiting]);
    let mut courier = Courier::sharing(outbox.clone());
    courier.next(std::slice::from_ref(&thread)).unwrap();
    assert_eq!(standings(&outbox, &thread), [Standing::Sent]);
    assert_eq!(courier.answered(&id, Ok(Response::Ok)), None);
    assert_eq!(standings(&outbox, &thread), [Standing::Arrived], "it is gone before the conversation shows it");
    assert!(outbox.told(named_by(&queued(&id))));
    assert!(outbox.of(&thread.id).is_empty(), "it shows twice");
}

#[test]
fn a_message_told_before_its_answer_shows_once() {
    let (outbox, thread) = (Outbox::default(), thread("t"));
    let id = write(&outbox, &thread, "one");
    let mut courier = Courier::sharing(outbox.clone());
    courier.next(std::slice::from_ref(&thread)).unwrap();
    assert!(outbox.told(named_by(&queued(&id))));
    assert_eq!(courier.answered(&id, Ok(Response::Ok)), None);
    assert!(outbox.of(&thread.id).is_empty());
    assert!(courier.next(&[thread]).is_none());
}

#[test]
fn the_messages_of_a_thread_go_one_after_the_other() {
    let (outbox, first, second) = (Outbox::default(), thread("a"), thread("b"));
    let threads = [first.clone(), second.clone()];
    let one = write(&outbox, &first, "one");
    write(&outbox, &first, "two");
    write(&outbox, &second, "other");
    let (mut here, mut watching) = (Courier::sharing(outbox.clone()), Courier::sharing(outbox.clone()));
    assert_eq!(text_of(&here.next(&threads).unwrap().1), "one");
    assert_eq!(text_of(&watching.next(&threads).unwrap().1), "other");
    assert!(here.next(&threads).is_none() && watching.next(&threads).is_none());
    here.answered(&one, Ok(Response::Ok));
    assert_eq!(text_of(&watching.next(&threads).unwrap().1), "two");
}

#[test]
fn a_message_whose_answer_the_connection_ended_is_sent_again_under_its_name() {
    let (outbox, thread) = (Outbox::default(), thread("t"));
    let id = write(&outbox, &thread, "one");
    let mut courier = Courier::sharing(outbox.clone());
    let (_, first) = courier.next(std::slice::from_ref(&thread)).unwrap();
    assert_eq!(courier.answered(&id, Err(cut())), None);
    assert_eq!(standings(&outbox, &thread), [Standing::Waiting]);
    let unsent = outbox.get(&id).unwrap();
    assert!(!unsent.is_editable(), "changed, it could reach the agent twice");
    assert!(unsent.is_droppable());
    courier.connected();
    assert_eq!(courier.next(&[thread]).unwrap(), (id, first));
}

#[test]
fn a_client_that_goes_away_leaves_its_messages_to_the_others() {
    let (outbox, thread) = (Outbox::default(), thread("t"));
    let id = write(&outbox, &thread, "one");
    let mut gone = Courier::sharing(outbox.clone());
    gone.next(std::slice::from_ref(&thread)).unwrap();
    drop(gone);
    assert_eq!(Courier::sharing(outbox).next(&[thread]).unwrap().0, id);
}

#[test]
fn a_refused_message_waits_for_the_user_and_lets_the_next_go() {
    let (outbox, thread) = (Outbox::default(), thread("t"));
    let threads = [thread.clone()];
    let id = write(&outbox, &thread, "one");
    write(&outbox, &thread, "two");
    let mut courier = Courier::sharing(outbox.clone());
    courier.next(&threads).unwrap();
    courier.answered(&id, Err(ErrorBody::new(ErrorCode::Conflict, "it moved")));
    assert_eq!(standings(&outbox, &thread), [Standing::Refused("it moved".into()), Standing::Waiting]);
    let (second, _) = courier.next(&threads).unwrap();
    courier.answered(&second, Ok(Response::Ok));
    assert!(courier.next(&threads).is_none(), "a refused message went by itself");
    outbox.send_again(&id, Some(&thread));
    assert_eq!(courier.next(&threads).unwrap().0, id);
    courier.answered(&id, Err(ErrorBody::new(ErrorCode::Conflict, "it moved")));
    assert_eq!(outbox.take_to_edit(&id).unwrap().text, "one");
    assert!(outbox.get(&id).is_none());
}

#[test]
fn a_host_that_knows_no_names_is_sent_the_message_as_before() {
    let (outbox, thread) = (Outbox::default(), thread("t"));
    let threads = [thread.clone()];
    let id = write(&outbox, &thread, "one");
    let mut courier = Courier::sharing(outbox.clone());
    courier.next(&threads).unwrap();
    let request = courier.answered(&id, Err(too_old())).unwrap();
    assert!(matches!(request, Request::SendMessageAt { workspace_revision: 1, .. }));
    assert_eq!(standings(&outbox, &thread), [Standing::Sent]);
    let busy = ErrorBody::new(ErrorCode::Conflict, "a turn is already running in this thread");
    assert!(matches!(courier.answered(&id, Err(busy)), Some(Request::Enqueue { .. })));
    assert_eq!(courier.answered(&id, Ok(Response::Ok)), None);
    assert!(outbox.of(&thread.id).is_empty(), "nothing would tell that it arrived");
    write(&outbox, &thread, "two");
    assert!(matches!(courier.next(&threads).unwrap().1, Request::SendMessageAt { .. }), "it is asked again for what it does not know");
}

#[test]
fn the_user_is_asked_about_a_message_an_old_host_may_have() {
    let (outbox, thread) = (Outbox::default(), thread("t"));
    let threads = [thread.clone()];
    let id = write(&outbox, &thread, "one");
    let mut courier = Courier::sharing(outbox.clone());
    courier.next(&threads).unwrap();
    courier.answered(&id, Err(too_old())).unwrap();
    courier.answered(&id, Err(cut()));
    courier.connected();
    assert_eq!(standings(&outbox, &thread), [Standing::Unsure]);
    assert!(courier.next(&threads).is_none(), "it could reach the agent twice");
    outbox.send_again(&id, Some(&thread));
    assert_eq!(courier.next(&threads).unwrap().0, id);
}

#[test]
fn a_message_tried_by_name_is_not_sent_without_it() {
    let (outbox, thread) = (Outbox::default(), thread("t"));
    let threads = [thread.clone()];
    let (id, other) = (write(&outbox, &thread, "one"), write(&outbox, &thread, "two"));
    let mut courier = Courier::sharing(outbox.clone());
    courier.next(&threads).unwrap();
    courier.answered(&id, Err(cut()));
    courier.connected();
    courier.next(&threads).unwrap();
    assert_eq!(courier.answered(&id, Err(too_old())), None);
    assert_eq!(standings(&outbox, &thread), [Standing::Unsure, Standing::Waiting]);
    assert_eq!(courier.next(&threads).unwrap().0, other);
}

#[test]
fn a_message_written_while_its_thread_moves_goes_once_it_has() {
    let (outbox, mut thread) = (Outbox::default(), thread("t"));
    outbox.write(&thread.id, Some(&thread), true, "one".into(), Vec::new(), Delivery::NextTurn);
    let mut courier = Courier::sharing(outbox.clone());
    assert!(courier.next(std::slice::from_ref(&thread)).is_none());
    assert_eq!(standings(&outbox, &thread), [Standing::Held]);
    thread.workspace_revision = 2;
    outbox.workspace_chosen(&thread.id, Ok(Some(&thread)));
    let (_, request) = courier.next(std::slice::from_ref(&thread)).unwrap();
    assert!(matches!(request, Request::DeliverMessage { workspace_revision: Some(2), .. }));

    outbox.write(&thread.id, Some(&thread), true, "two".into(), Vec::new(), Delivery::NextTurn);
    outbox.workspace_chosen(&thread.id, Err("no such branch"));
    assert_eq!(standings(&outbox, &thread), [Standing::Sent, Standing::Refused("no such branch".into())]);
}

#[test]
fn a_thread_that_got_the_worktree_it_waited_for_did_not_move() {
    let (outbox, mut thread) = (Outbox::default(), thread("t"));
    thread.workspace = ThreadWorkspace::NewWorktree { base: None };
    write(&outbox, &thread, "one");
    let sent_at = |thread: &Thread| match Courier::sharing(outbox.clone()).next(std::slice::from_ref(thread)).unwrap().1 {
        Request::DeliverMessage { workspace_revision, .. } => workspace_revision,
        other => panic!("{other:?}"),
    };
    assert_eq!(sent_at(&thread), Some(1));
    thread.workspace_revision = 2;
    assert_eq!(sent_at(&thread), Some(1), "it moved to the project's checkout");
    thread.workspace = ThreadWorkspace::Worktree { path: "/w".into(), branch: "b".into(), base: "main".into() };
    thread.private_created = true;
    assert_eq!(sent_at(&thread), Some(2));
    thread.workspace_revision = 3;
    assert_eq!(sent_at(&thread), Some(1), "it moved again since");
}

#[test]
fn a_draft_is_not_typed_again_once_its_message_waits() {
    let (outbox, thread) = (Outbox::default(), thread("t"));
    write(&outbox, &thread, "fix it\n\npasted");
    assert!(outbox.says(&thread.id, "fix it "));
    assert!(!outbox.says(&thread.id, "test it"));
}

#[test]
fn a_conversation_that_came_whole_shows_what_arrived_before_it_was_asked_for() {
    let (outbox, thread) = (Outbox::default(), thread("t"));
    let model = empty_model(&thread);
    let id = write(&outbox, &thread, "one");
    let mut courier = Courier::sharing(outbox.clone());
    courier.next(std::slice::from_ref(&thread)).unwrap();
    outbox.conversation_asked(&thread.id);
    courier.answered(&id, Ok(Response::Ok));
    assert!(!outbox.conversation_came(&model), "it was asked for before the message arrived");
    outbox.conversation_asked(&thread.id);
    assert!(outbox.conversation_came(&model));
    assert!(outbox.of(&thread.id).is_empty());
}

#[test]
fn a_message_the_host_had_before_is_over_once_its_conversation_is_current() {
    let (outbox, thread) = (Outbox::default(), thread("t"));
    let id = write(&outbox, &thread, "one");
    let mut courier = Courier::sharing(outbox.clone());
    courier.next(std::slice::from_ref(&thread)).unwrap();
    courier.answered(&id, Ok(Response::TakenBefore));
    assert_eq!(standings(&outbox, &thread), [Standing::Arrived], "the conversation shown is from before");
    assert!(outbox.conversation_is_current(&thread.id));
    assert!(outbox.of(&thread.id).is_empty());
}

fn empty_model(thread: &Thread) -> ThreadModel {
    ThreadModel::from_snapshot(loft_protocol::Snapshot::Thread {
        seq: 0,
        thread: thread.clone(),
        turns: Vec::new(),
        items: Vec::new(),
        requests: Vec::new(),
        queue: Vec::new(),
        older: false,
        outline: Vec::new(),
    })
    .unwrap()
}

#[test]
fn unsent_messages_survive_the_program() {
    let dir = tempfile::tempdir().unwrap();
    let thread = thread("t");
    let file = Attachment { name: "a.png".into(), mime: "image/png".into(), data: vec![1, 2, 3].into(), path: None };
    let outbox = Outbox::open(dir.path());
    let id = outbox.write(&thread.id, Some(&thread), false, "one".into(), vec![file.clone()], Delivery::Steer);
    write(&outbox, &thread, "two");
    outbox.write(&thread.id, Some(&thread), true, "three".into(), Vec::new(), Delivery::Queue);
    let mut courier = Courier::sharing(outbox.clone());
    courier.next(std::slice::from_ref(&thread)).unwrap();
    // The program ends without its answer.
    drop((courier, outbox));

    let outbox = Outbox::open(dir.path());
    let kept = outbox.of(&thread.id);
    assert_eq!(kept.iter().map(|message| message.text.as_str()).collect::<Vec<_>>(), ["one", "two", "three"]);
    assert_eq!((&kept[0].id, kept[0].delivery, &*kept[0].files), (&id, Delivery::Steer, &vec![file]));
    assert!(!kept[0].is_editable() && kept[1].is_editable());
    assert!(matches!(kept[2].standing(), Standing::Refused(_)), "nobody chooses its workspace any more");
    for message in &kept {
        outbox.drop_message(&message.id);
    }
    assert!(outbox.take_trouble().is_none());
    drop(outbox);
    assert!(Outbox::open(dir.path()).of(&thread.id).is_empty());
    let left: Vec<_> = std::fs::read_dir(dir.path().join("1")).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(left, ["lock"]);
}

#[test]
fn a_message_that_arrived_is_not_sent_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let thread = thread("t");
    let outbox = Outbox::open(dir.path());
    let id = write(&outbox, &thread, "one");
    let mut courier = Courier::sharing(outbox.clone());
    courier.next(std::slice::from_ref(&thread)).unwrap();
    courier.answered(&id, Ok(Response::Ok));
    assert_eq!(standings(&outbox, &thread), [Standing::Arrived]);
    drop((courier, outbox));
    assert!(Outbox::open(dir.path()).of(&thread.id).is_empty());
}

#[test]
fn programs_that_run_at_once_keep_their_messages_apart() {
    let dir = tempfile::tempdir().unwrap();
    let thread = thread("t");
    let (desktop, terminal) = (Outbox::open(dir.path()), Outbox::open(dir.path()));
    write(&desktop, &thread, "desktop");
    write(&terminal, &thread, "terminal");
    drop(terminal);
    let third = Outbox::open(dir.path());
    let texts = |outbox: &Outbox| outbox.of(&thread.id).into_iter().map(|message| message.text).collect::<Vec<_>>();
    assert_eq!((texts(&desktop), texts(&third)), (vec!["desktop".to_owned()], vec!["terminal".to_owned()]));
    drop((desktop, third));
    assert_eq!(texts(&Outbox::open(dir.path())), ["desktop", "terminal"]);
}

#[test]
fn a_program_that_runs_takes_over_what_another_left_unsent() {
    let dir = tempfile::tempdir().unwrap();
    let thread = thread("t");
    let (desktop, terminal) = (Outbox::open(dir.path()), Outbox::open(dir.path()));
    write(&terminal, &thread, "terminal");
    write(&desktop, &thread, "desktop");
    assert!(!desktop.take_left(), "the terminal still has it");
    drop(terminal);
    assert!(desktop.take_left());
    assert_eq!(desktop.of(&thread.id).into_iter().map(|message| message.text).collect::<Vec<_>>(), ["terminal", "desktop"]);
    assert!(!desktop.take_left(), "it has it already");
}

#[test]
fn a_file_that_cannot_be_read_stays_and_is_told() {
    let dir = tempfile::tempdir().unwrap();
    let outbox = Outbox::open(dir.path());
    write(&outbox, &thread("t"), "one");
    drop(outbox);
    let broken = dir.path().join("1").join("broken.json");
    std::fs::write(&broken, "{").unwrap();
    let outbox = Outbox::open(dir.path());
    assert_eq!(outbox.of(&ThreadId("t".into())).len(), 1);
    assert!(outbox.take_trouble().unwrap().contains("broken.json"));
    assert!(broken.exists());
}

#[cfg(unix)]
#[test]
fn only_the_user_reads_the_messages() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("outbox");
    let outbox = Outbox::open(&root);
    let file = Attachment { name: "a".into(), mime: "text/plain".into(), data: vec![1].into(), path: None };
    let id = outbox.write(&ThreadId("t".into()), None, false, "one".into(), vec![file], Delivery::Queue);
    for (path, mode) in [(root.clone(), 0o700), (root.join("1"), 0o700), (root.join(format!("1/{id}.json")), 0o600), (root.join(format!("1/{id}.files")), 0o600)] {
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, mode, "{}", path.display());
    }
}

/// A host that takes each name once, or, too old for names, everything it is sent.
struct Host {
    is_old: bool,
    has: Vec<(Option<MessageId>, String)>,
}

impl Host {
    fn take(&mut self, request: &Request) -> Result<Response, ErrorBody> {
        let name = match request {
            Request::DeliverMessage { .. } if self.is_old => return Err(too_old()),
            Request::DeliverMessage { message_id, .. } => Some(message_id.clone()),
            _ => None,
        };
        if name.is_some() && self.has.iter().any(|(had, _)| *had == name) {
            return Ok(Response::TakenBefore);
        }
        self.has.push((name, text_of(request).to_owned()));
        Ok(Response::Ok)
    }
}

/// Numbers that look random and are the same in every run.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % sides
    }
}

/// Write, send, cut the connection before or after the host took it, tell before or after the
/// answer, and restart, in many orders: every message shows once at any time and reaches the
/// host once, in the order written, but for those the user is asked about. Only some of the
/// orders have the program restart, since the disk takes its time.
#[test]
fn no_order_of_events_loses_or_doubles_a_message() {
    for seed in 0..1000 {
        let restarts = seed < 40;
        let dir = tempfile::tempdir().unwrap();
        let thread = thread("t");
        let threads = [thread.clone()];
        let mut dice = Dice(seed);
        let mut host = Host { is_old: seed % 4 == 3, has: Vec::new() };
        let mut outbox = if restarts { Outbox::open(dir.path()) } else { Outbox::default() };
        let mut courier = Courier::sharing(outbox.clone());
        let mut written: Vec<String> = Vec::new();
        let mut asked = HashSet::new();
        for step in 0..60 {
            let ends = step > 45;
            if !ends && dice.roll(3) == 0 {
                written.push(format!("{}", written.len()));
                write(&outbox, &thread, written.last().unwrap());
            }
            if restarts && dice.roll(6) == 0 {
                drop(courier);
                drop(outbox);
                outbox = Outbox::open(dir.path());
                courier = Courier::sharing(outbox.clone());
            }
            let mut asking = courier.next(&threads);
            while let Some((id, request)) = asking {
                let fate = if ends { 3 } else { dice.roll(5) };
                let answer = match fate {
                    0 => Err(cut()),
                    1 => {
                        let _ = host.take(&request);
                        Err(cut())
                    }
                    _ => host.take(&request),
                };
                let tells = host.has.iter().filter_map(|(name, _)| name.as_ref()).cloned().collect::<Vec<_>>();
                if fate == 2 {
                    outbox.told(&tells);
                }
                let shown = outbox.of(&thread.id).iter().any(|message| message.id == id);
                assert!(shown || tells.contains(&id), "seed {seed}: message {id} shows nowhere");
                let next = courier.answered(&id, answer);
                outbox.told(&tells);
                asking = next.map(|request| (id, request));
            }
            for message in outbox.of(&thread.id) {
                assert!(!host.has.iter().any(|(name, _)| name.as_ref() == Some(&message.id)) || message.standing() == Standing::Waiting, "seed {seed}");
                if message.standing() == Standing::Unsure {
                    asked.insert(message.text.clone());
                    outbox.drop_message(&message.id);
                }
            }
        }
        while let Some((id, request)) = courier.next(&threads) {
            let mut answer = host.take(&request);
            while let Some(request) = courier.answered(&id, answer) {
                answer = host.take(&request);
            }
        }
        let sure = |text: &&String| !asked.contains(*text);
        let arrived: Vec<&String> = host.has.iter().map(|(_, text)| text).filter(sure).collect();
        assert_eq!(arrived, written.iter().filter(sure).collect::<Vec<_>>(), "seed {seed}");
        assert!(host.is_old || asked.is_empty());
        for text in &asked {
            assert!(host.has.iter().filter(|(_, had)| had == text).count() <= 1, "seed {seed}: {text} arrived twice");
        }
    }
}

/// The message `id` in the conversation.
fn said(id: &MessageId, status: ItemStatus) -> Item {
    Item {
        id: ItemId::new(),
        thread_id: ThreadId("t".into()),
        turn_id: None,
        parent_id: None,
        ordinal: 1,
        body: ItemBody::UserMessage { text: "one".into(), attachments: Vec::new(), message_id: Some(id.clone()) },
        status,
        started_at_ms: None,
        updated_at_ms: 0,
    }
}

#[test]
fn what_an_item_says_names_its_message() {
    let id = MessageId::new();
    assert_eq!(named_by(&Event::ItemUpserted { item: said(&id, ItemStatus::Completed) }), [&id]);
}

#[test]
fn only_a_message_the_agent_has_shows_blue_checks() {
    let id = MessageId::new();
    for (status, checks) in [(ItemStatus::InProgress, Checks::Two), (ItemStatus::Failed, Checks::Two), (ItemStatus::Completed, Checks::Blue)] {
        assert_eq!(Checks::of(&said(&id, status), "one"), Some(checks));
    }
    let own = format!("{} A thread finished.", crate::items::FROM_CODE_CODE);
    assert_eq!(Checks::of(&said(&id, ItemStatus::Completed), &own), None);
}

#[test]
fn a_folder_that_cannot_be_used_is_told_and_nothing_is_lost_meanwhile() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("outbox");
    std::fs::write(&file, "").unwrap();
    let (outbox, thread) = (Outbox::open(&file), thread("t"));
    assert!(outbox.take_trouble().unwrap().contains("outbox"));
    write(&outbox, &thread, "one");
    assert_eq!(standings(&outbox, &thread), [Standing::Waiting]);
}
