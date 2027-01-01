use super::*;
use code_code_core::terminal::{TerminalScreen, TerminalSize};
use code_code_core::workspace::Reply;
use code_code_remote_protocol::{PROTOCOL, Peer};
use serde_json::json;
use std::path::Path;
use tokio::io::{AsyncReadExt as _, DuplexStream};

/// A session over `stream`, as a phone's.
async fn connect<S>(stream: S) -> Result<(Session, mpsc::UnboundedReceiver<Event>)>
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    Session::connect(stream, &Caller::named("me@phone")).await
}

/// The other side of a session, saying what a test tells it to.
struct Server {
    heard: FramedRead<tokio::io::ReadHalf<DuplexStream>, Codec>,
    says: FramedWrite<tokio::io::WriteHalf<DuplexStream>, Codec>,
}

impl Server {
    async fn next(&mut self) -> Value {
        self.heard.next().await.unwrap().unwrap()
    }

    async fn say(&mut self, message: Value) {
        self.says.send(message).await.unwrap();
    }

    /// The id of the request it hears next, which must be `request`.
    async fn asked(&mut self, request: Value) -> u64 {
        let message = self.next().await;
        assert_eq!(message["Request"]["request"], request);
        message["Request"]["id"].as_u64().unwrap()
    }
}

fn welcome(protocol: Option<u32>) -> Value {
    json!({ "Welcome": { "version": Peer::this().version, "frontend": 1, "computer": "me@workpc", "home": "/home/me", "protocol": protocol, "openings": [] } })
}

/// A session with a server that welcomes it.
async fn connected() -> (Session, mpsc::UnboundedReceiver<Event>, Server) {
    let (ours, theirs) = tokio::io::duplex(64 * 1024);
    let (input, output) = tokio::io::split(theirs);
    let mut server = Server { heard: FramedRead::new(input, Codec::default()), says: FramedWrite::new(output, Codec::default()) };
    let connecting = tokio::spawn(connect(ours));
    let hello = server.next().await;
    assert_eq!(hello["Hello"]["protocol"], json!(PROTOCOL));
    server.say(welcome(Some(PROTOCOL))).await;
    let (session, events) = connecting.await.unwrap().unwrap();
    (session, events, server)
}

fn project(name: &str) -> Value {
    json!({ "name": name, "path": format!("C:\\work\\{name}.sln"), "dir": "C:\\work", "kind": "dotnet", "detail": "main" })
}

#[tokio::test]
async fn terminal_keeps_changes_between_paints_and_unsubscribes_on_drop() {
    use code_code_core::terminal::ScreenLine;
    use protocol::screen::ScreenDelta;

    let (session, _, mut server) = connected().await;
    let opening = tokio::spawn(async move {
        session.watch_terminal("/project".into(), Some(("thread".into(), 5)), "terminal:1".into()).await.unwrap()
    });
    let request = server.next().await;
    let id = request["Request"]["id"].as_u64().unwrap();
    let watch = request["Request"]["request"]["WatchTerminal"]["watch"].as_u64().unwrap();
    assert_eq!(request["Request"]["request"]["WatchTerminal"]["thread"], json!(["thread", 5]));
    let size = TerminalSize { lines: 2, ..Default::default() };
    let mut screen = TerminalScreen::default();
    for (row, text) in ["first", "second"].into_iter().enumerate() {
        let old = screen.clone();
        screen.lines.resize_with(2, ScreenLine::default);
        screen.lines[row].text = text.into();
        let delta = ScreenDelta::between(&old, &screen);
        server.say(protocol::encode(&ServerMessage::TerminalFrame { watch, frame: Some((size, delta)) }).unwrap()).await;
    }
    server.say(protocol::encode(&ServerMessage::Response { id, result: Ok(Response::Reply(Reply::Done)) }).unwrap()).await;
    let mut view = opening.await.unwrap();
    assert_eq!(view.next_frame().await.unwrap(), Some((size, screen)));
    let keep = view.session.clone();
    drop(view);
    assert_eq!(server.next().await, json!({"UnwatchTerminal": {"watch": watch}}));
    assert!(lock(&keep.inner.shared.routes).watches.terminals.is_empty());
}

#[tokio::test]
async fn the_welcome_says_who_is_there() {
    let (session, _, _server) = connected().await;
    let Welcome { peer, computer, home, .. } = session.welcome();
    assert_eq!((peer, computer.as_str(), home.as_deref()), (&Peer::this(), "me@workpc", Some(Path::new("/home/me"))));
    assert_eq!(peer.mismatch(), None);
}

#[tokio::test]
async fn another_protocol_connects_with_a_warning() {
    let (ours, theirs) = tokio::io::duplex(64 * 1024);
    let (input, output) = tokio::io::split(theirs);
    let mut server = Server { heard: FramedRead::new(input, Codec::default()), says: FramedWrite::new(output, Codec::default()) };
    let connecting = tokio::spawn(connect(ours));
    server.next().await;
    server.say(welcome(Some(PROTOCOL + 1))).await;
    let (session, _) = connecting.await.unwrap().unwrap();
    let mismatch = session.welcome().peer.mismatch().unwrap();
    assert!(mismatch.contains(&format!("protocol {}", PROTOCOL + 1)));
}

#[tokio::test]
async fn a_code_code_that_cannot_check_where_a_thread_works_is_asked_nothing_of_its_workspace() {
    let (ours, theirs) = tokio::io::duplex(64 * 1024);
    let (input, output) = tokio::io::split(theirs);
    let mut server = Server { heard: FramedRead::new(input, Codec::default()), says: FramedWrite::new(output, Codec::default()) };
    let connecting = tokio::spawn(connect(ours));
    server.next().await;
    server.say(welcome(Some(1))).await;
    let (session, _) = connecting.await.unwrap().unwrap();
    let refused = session.call(calls::thread_tool("/src/shop".into(), "t1".into(), 1, "get_git_changes", json!({}))).await.unwrap_err();
    assert!(refused.to_string().contains("too old"), "{refused:#}");
    session.close();
    assert!(server.heard.next().await.is_none(), "the request went to the older code-code");
}

#[tokio::test]
async fn the_project_list_comes_then_each_change() {
    let (session, mut events, mut server) = connected().await;
    let watching = tokio::spawn({
        let session = session.clone();
        async move { session.call(calls::watch_projects()).await }
    });
    let id = server.asked(json!("WatchProjects")).await;
    server.say(json!({ "Update": { "workspace": 1, "update": {} } })).await;
    server.say(json!({ "Response": { "id": id, "result": { "Ok": { "Projects": [project("api")] } } } })).await;
    let projects = watching.await.unwrap().unwrap();
    assert_eq!(projects.iter().map(|project| project.path.as_path()).collect::<Vec<_>>(), [Path::new("C:\\work\\api.sln")]);
    server.say(json!({ "Projects": [project("api"), project("web")] })).await;
    let Some(Event::Projects(changed)) = events.recv().await else {
        panic!("the change didn't come");
    };
    assert_eq!(changed.len(), 2);
}

#[tokio::test]
async fn a_failed_request_says_why() {
    let (session, _, mut server) = connected().await;
    let listing = tokio::spawn({
        let session = session.clone();
        async move { session.call(calls::list_directory(Some("/nowhere".into()))).await }
    });
    let id = server.asked(json!({ "ListDirectory": { "path": "/nowhere" } })).await;
    server.say(json!({ "Response": { "id": id, "result": { "Err": "Could not read /nowhere" } } })).await;
    assert_eq!(listing.await.unwrap().unwrap_err().to_string(), "Could not read /nowhere");
}

#[tokio::test]
async fn the_end_of_the_connection_fails_what_waits_and_says_so() {
    let (session, mut events, mut server) = connected().await;
    let waiting = tokio::spawn({
        let session = session.clone();
        async move { session.call(calls::tool("get_status", json!({}))).await }
    });
    server.asked(json!({ "Tool": { "name": "get_status", "args": {} } })).await;
    drop(server);
    assert!(waiting.await.unwrap().is_err());
    assert!(matches!(events.recv().await, Some(Event::Ended(_))));
    assert!(session.call(calls::tool("get_status", json!({}))).await.is_err());
}

#[tokio::test]
async fn a_chats_frames_travel_both_ways_until_the_host_hangs_up() {
    let (session, _, mut server) = connected().await;
    let opening = tokio::spawn({
        let session = session.clone();
        async move { session.open_chat().await }
    });
    let id = server.asked(json!("OpenChat")).await;
    server.say(json!({ "Response": { "id": id, "result": { "Ok": { "Chat": { "chat": 4 } } } } })).await;
    let mut chat = opening.await.unwrap().unwrap();

    let hello = br#"{"Hello":{}}"#;
    chat.write_all(&(hello.len() as u32).to_be_bytes()).await.unwrap();
    chat.write_all(hello).await.unwrap();
    assert_eq!(server.next().await, json!({ "Chat": { "chat": 4, "frame": r#"{"Hello":{}}"# } }));

    server.say(json!({ "ChatFrame": { "chat": 4, "frame": "{\"Welcome\":{}}" } })).await;
    let mut length = [0u8; 4];
    chat.read_exact(&mut length).await.unwrap();
    let mut frame = vec![0u8; u32::from_be_bytes(length) as usize];
    chat.read_exact(&mut frame).await.unwrap();
    assert_eq!(frame, br#"{"Welcome":{}}"#);

    server.say(json!({ "ChatEnded": { "chat": 4 } })).await;
    let mut rest = Vec::new();
    chat.read_to_end(&mut rest).await.unwrap();
    assert!(rest.is_empty());
    drop(chat);
    assert_eq!(server.next().await, json!({ "CloseChat": { "chat": 4 } }));
}

/// How long a test waits for what should already have happened.
const SOON: Duration = Duration::from_secs(5);

#[tokio::test]
async fn a_chat_the_host_ends_at_once_still_ends_for_its_client() {
    let (session, _, mut server) = connected().await;
    let opening = tokio::spawn(async move { session.open_chat().await });
    let id = server.asked(json!("OpenChat")).await;
    server.say(json!({ "Response": { "id": id, "result": { "Ok": { "Chat": { "chat": 4 } } } } })).await;
    server.say(json!({ "ChatEnded": { "chat": 4 } })).await;
    let mut chat = opening.await.unwrap().unwrap();
    let mut rest = Vec::new();
    tokio::time::timeout(SOON, chat.read_to_end(&mut rest)).await.expect("the chat didn't end").unwrap();
    assert!(rest.is_empty());
}

#[tokio::test]
async fn an_answer_that_does_not_read_fails_its_request_and_the_session_goes_on() {
    let (session, _, mut server) = connected().await;
    let watching = tokio::spawn({
        let session = session.clone();
        async move { session.call(calls::watch_projects()).await }
    });
    let id = server.asked(json!("WatchProjects")).await;
    server.say(json!({ "Response": { "id": id, "result": { "Ok": { "Projects": [{ "path": "test" }] } } } })).await;
    let watched = tokio::time::timeout(SOON, watching).await.expect("the request still waits").unwrap();
    assert!(watched.unwrap_err().to_string().contains("unreadable"));

    let listing = tokio::spawn(async move { session.call(calls::list_directory(None)).await });
    let id = server.asked(json!({ "ListDirectory": { "path": null } })).await;
    server.say(json!({ "Response": { "id": id, "result": { "Err": "no home" } } })).await;
    assert_eq!(listing.await.unwrap().unwrap_err().to_string(), "no home");
}

#[tokio::test]
async fn a_message_that_does_not_read_ends_the_session() {
    let (session, mut events, mut server) = connected().await;
    let waiting = tokio::spawn(async move { session.call(calls::tool("get_status", json!({}))).await });
    server.asked(json!({ "Tool": { "name": "get_status", "args": {} } })).await;
    server.say(json!({ "NoSuchMessage": {} })).await;
    assert!(tokio::time::timeout(SOON, waiting).await.expect("the request still waits").unwrap().is_err());
    assert!(matches!(events.recv().await, Some(Event::Ended(why)) if why.contains("unreadable")));
}

#[tokio::test]
async fn a_connection_that_takes_nothing_more_ends_the_session() {
    let (our_input, their_output) = tokio::io::duplex(64 * 1024);
    let (our_output, their_input) = tokio::io::duplex(64 * 1024);
    let mut says = FramedWrite::new(their_output, Codec::default());
    let mut heard = FramedRead::new(their_input, Codec::default());
    let connecting = tokio::spawn(connect(tokio::io::join(our_input, our_output)));
    heard.next().await.unwrap().unwrap();
    says.send(welcome(Some(PROTOCOL))).await.unwrap();
    let (session, mut events) = connecting.await.unwrap().unwrap();
    drop(heard);
    let watched = tokio::time::timeout(SOON, session.call(calls::watch_projects())).await.expect("the request still waits");
    assert!(watched.is_err());
    assert!(session.has_ended(), "a request failed by the end found the session going on");
    assert!(matches!(events.recv().await, Some(Event::Ended(_))));
}

#[tokio::test]
async fn a_request_given_up_leaves_no_answer_waiting() {
    let (session, _, mut server) = connected().await;
    let waiting = tokio::spawn({
        let session = session.clone();
        async move { session.call(calls::tool("get_status", json!({}))).await }
    });
    server.asked(json!({ "Tool": { "name": "get_status", "args": {} } })).await;
    waiting.abort();
    assert!(waiting.await.unwrap_err().is_cancelled());
    assert!(lock(&session.inner.shared.routes).answers.is_empty());
}

#[tokio::test]
async fn closing_fails_what_waits_and_says_so() {
    let (session, mut events, mut server) = connected().await;
    let waiting = tokio::spawn({
        let session = session.clone();
        async move { session.call(calls::tool("get_status", json!({}))).await }
    });
    server.asked(json!({ "Tool": { "name": "get_status", "args": {} } })).await;
    session.close();
    assert!(waiting.await.unwrap().is_err());
    assert!(matches!(events.recv().await, Some(Event::Ended(_))));
    assert!(session.call(calls::tool("get_status", json!({}))).await.is_err());
    assert!(server.heard.next().await.is_none(), "the connection stayed open");
}

/// A chat frame larger than the stream holds: the writer waits in it
/// until the server reads.
fn blocking_frame() -> Value {
    protocol::chat(1, "a".repeat(200_000))
}

/// Whether the server hears nothing more for a while.
async fn hears_nothing(server: &mut Server) -> bool {
    tokio::time::timeout(SOON, server.next()).await.is_err()
}

#[tokio::test(start_paused = true)]
async fn a_request_out_of_time_before_it_was_written_is_never_written() {
    let (session, _, mut server) = connected().await;
    session.send(blocking_frame()).await.unwrap();
    let reverting = tokio::spawn({
        let session = session.clone();
        async move { session.call(calls::tool("revert_git_changes", json!({ "paths": ["a.rs"] }))).await }
    });
    let failed = reverting.await.unwrap().unwrap_err();
    assert!(failed.downcast_ref::<OutcomeUnknown>().is_none(), "{failed}");
    assert!(failed.to_string().contains("wasn't sent"), "{failed}");
    assert!(lock(&session.inner.shared.routes).answers.is_empty());

    assert!(server.next().await.get("Chat").is_some());
    let listing = tokio::spawn(async move { session.call(calls::list_directory(None)).await });
    let id = server.asked(json!({ "ListDirectory": { "path": null } })).await;
    server.say(json!({ "Response": { "id": id, "result": { "Err": "no home" } } })).await;
    assert_eq!(listing.await.unwrap().unwrap_err().to_string(), "no home");
}

#[tokio::test(start_paused = true)]
async fn a_request_given_up_before_it_was_written_is_never_written() {
    let (session, _, mut server) = connected().await;
    session.send(blocking_frame()).await.unwrap();
    let reverting = tokio::spawn({
        let session = session.clone();
        async move { session.call(calls::tool("revert_git_changes", json!({ "paths": ["a.rs"] }))).await }
    });
    tokio::task::yield_now().await;
    assert_eq!(lock(&session.inner.shared.routes).answers.len(), 1, "the request isn't waiting yet");
    reverting.abort();
    assert!(reverting.await.unwrap_err().is_cancelled());
    assert!(server.next().await.get("Chat").is_some());
    let listing = tokio::spawn(async move { session.call(calls::list_directory(None)).await });
    server.asked(json!({ "ListDirectory": { "path": null } })).await;
    drop(listing);
}

#[tokio::test(start_paused = true)]
async fn a_request_written_and_never_answered_has_an_unknown_outcome() {
    let (session, _, mut server) = connected().await;
    let reverting = tokio::spawn({
        let session = session.clone();
        async move { session.call(calls::tool("revert_git_changes", json!({ "paths": ["a.rs"] }))).await }
    });
    server.asked(json!({ "Tool": { "name": "revert_git_changes", "args": { "paths": ["a.rs"] } } })).await;
    let failed = reverting.await.unwrap().unwrap_err();
    assert!(failed.downcast_ref::<OutcomeUnknown>().is_some(), "{failed}");
    assert!(hears_nothing(&mut server).await, "the request was asked again");
    let listing = tokio::spawn(async move { session.call(calls::list_directory(None)).await });
    server.asked(json!({ "ListDirectory": { "path": null } })).await;
    drop(listing);
}

#[tokio::test(start_paused = true)]
async fn a_request_given_up_while_it_is_written_is_written_whole() {
    let (session, _, mut server) = connected().await;
    let large = json!({ "text": "a".repeat(200_000) });
    let reverting = tokio::spawn({
        let (session, large) = (session.clone(), large.clone());
        async move { session.call(calls::tool("edit_file", large)).await }
    });
    tokio::task::yield_now().await;
    reverting.abort();
    assert!(reverting.await.unwrap_err().is_cancelled());
    server.asked(json!({ "Tool": { "name": "edit_file", "args": large } })).await;
    let listing = tokio::spawn(async move { session.call(calls::list_directory(None)).await });
    server.asked(json!({ "ListDirectory": { "path": null } })).await;
    drop(listing);
}

#[tokio::test(start_paused = true)]
async fn closing_while_a_write_waits_stops_everything_at_once() {
    let (session, mut events, mut server) = connected().await;
    let opening = tokio::spawn({
        let session = session.clone();
        async move { session.open_chat().await }
    });
    let id = server.asked(json!("OpenChat")).await;
    server.say(json!({ "Response": { "id": id, "result": { "Ok": { "Chat": { "chat": 4 } } } } })).await;
    let mut chat = opening.await.unwrap().unwrap();
    session.send(blocking_frame()).await.unwrap();
    let flooding = tokio::spawn({
        let session = session.clone();
        async move {
            loop {
                if session.send(protocol::chat(1, "b".into())).await.is_err() {
                    return;
                }
            }
        }
    });
    let waiting = tokio::spawn({
        let session = session.clone();
        async move { session.call(calls::tool("get_status", json!({}))).await }
    });
    tokio::task::yield_now().await;
    session.close();
    session.close();
    assert!(matches!(events.recv().await, Some(Event::Ended(_))));
    tokio::time::timeout(SOON, session.inner.outgoing.closed()).await.expect("the writer goes on");
    tokio::time::timeout(SOON, flooding).await.expect("a sender still waits for room").unwrap();
    assert!(waiting.await.unwrap().is_err());
    let mut rest = Vec::new();
    tokio::time::timeout(SOON, chat.read_to_end(&mut rest)).await.expect("the chat didn't end").unwrap();
    assert!(events.try_recv().is_err(), "the end was said twice");
    assert!(!matches!(server.heard.next().await, Some(Ok(_))), "the cut frame was finished");
}

#[tokio::test(start_paused = true)]
async fn a_chat_opened_after_its_opener_left_is_closed_there() {
    let (session, _, mut server) = connected().await;
    let opening = tokio::spawn({
        let session = session.clone();
        async move { session.open_chat().await }
    });
    let id = server.asked(json!("OpenChat")).await;
    opening.abort();
    assert!(opening.await.unwrap_err().is_cancelled());
    server.say(json!({ "Response": { "id": id, "result": { "Ok": { "Chat": { "chat": 31 } } } } })).await;
    assert_eq!(server.next().await, json!({ "CloseChat": { "chat": 31 } }));

    let opening = tokio::spawn(async move { session.open_chat().await });
    let id = server.asked(json!("OpenChat")).await;
    server.say(json!({ "Response": { "id": id, "result": { "Ok": { "Chat": { "chat": 32 } } } } })).await;
    let mut chat = opening.await.unwrap().unwrap();
    server.say(json!({ "ChatFrame": { "chat": 32, "frame": "{}" } })).await;
    let mut length = [0u8; 4];
    chat.read_exact(&mut length).await.unwrap();
    assert_eq!(u32::from_be_bytes(length), 2);
}

/// A chat answered to request `id`, which waits for it from now on, and
/// the answer, delivered.
fn opened(session: &Session, id: u64, chat: u64) -> (Waiting<'_>, oneshot::Receiver<Answer>) {
    let (route, _frames) = chat_route();
    let (answer, answered) = oneshot::channel();
    let dispatch = Arc::new(Dispatch::new(Instant::now() + SOON));
    let waiting = session.inner.shared.wait(id, Waiter { answer, opening: Some(Opening::Chat(route)) }, dispatch).unwrap();
    session.inner.shared.answer(id, Ok(Response::Chat { chat }));
    (waiting, answered)
}

#[tokio::test(start_paused = true)]
async fn a_chat_answered_and_never_taken_is_closed_there() {
    let (session, _, mut server) = connected().await;
    let (waiting, answered) = opened(&session, 77, 9);
    assert!(lock(&session.inner.shared.routes).chats.contains_key(&9));
    drop(waiting);
    drop(answered);
    assert_eq!(server.next().await, json!({ "CloseChat": { "chat": 9 } }));
    assert!(!lock(&session.inner.shared.routes).chats.contains_key(&9));
}

#[tokio::test(start_paused = true)]
async fn the_closing_of_a_chat_no_one_took_goes_ahead_of_a_full_queue() {
    let (session, _, mut server) = connected().await;
    session.send(blocking_frame()).await.unwrap();
    let flooding = tokio::spawn({
        let session = session.clone();
        async move {
            for _ in 0..OUTGOING + 8 {
                let _ = session.send(protocol::chat(1, "b".into())).await;
            }
        }
    });
    tokio::task::yield_now().await;
    session.inner.shared.answer(99, Ok(Response::Chat { chat: 5 }));
    assert!(server.next().await.get("Chat").is_some());
    assert_eq!(server.next().await, json!({ "CloseChat": { "chat": 5 } }));
    flooding.abort();
}

#[tokio::test(start_paused = true)]
async fn too_many_chats_to_close_end_the_session() {
    let (session, mut events, _server) = connected().await;
    session.send(blocking_frame()).await.unwrap();
    tokio::task::yield_now().await;
    for chat in 0..=CONTROL as u64 {
        session.inner.shared.answer(1000 + chat, Ok(Response::Chat { chat }));
    }
    assert!(matches!(events.recv().await, Some(Event::Ended(why)) if why.contains("too many chats")));
}

/// A request the other side takes a byte at a time ends the session by the
/// request's deadline, not one wait per byte later.
#[tokio::test(start_paused = true)]
async fn a_request_taken_too_slowly_ends_the_session_by_its_deadline() {
    let (session, _, mut server) = connected().await;
    let sending = tokio::spawn({
        let session = session.clone();
        async move { session.call(calls::tool("edit_file", json!({ "text": "a".repeat(200_000) }))).await }
    });
    let mut byte = [0; 1];
    server.heard.get_mut().read_exact(&mut byte).await.unwrap();
    assert_eq!(byte, [b'C']);
    for _ in 0..4 {
        tokio::time::advance(STALL / 2).await;
        tokio::task::yield_now().await;
        if session.has_ended() {
            break;
        }
        server.heard.get_mut().read_exact(&mut byte).await.unwrap();
        tokio::task::yield_now().await;
    }
    assert!(sending.await.unwrap().unwrap_err().is::<OutcomeUnknown>());
    assert!(session.has_ended(), "the other side still holds the writer past the request's deadline");
}

/// A project list that comes as the session closes is said before its
/// end, or not at all.
#[tokio::test(start_paused = true)]
async fn ended_is_the_last_event_even_with_a_project_list_ready() {
    for _ in 0..64 {
        let (session, mut events, mut server) = connected().await;
        server.say(json!({ "Projects": [] })).await;
        session.close();
        drop(session);
        let mut ended = false;
        while let Some(event) = events.recv().await {
            assert!(!ended, "received {event:?} after Ended");
            ended = matches!(event, Event::Ended(_));
        }
        assert!(ended);
    }
}

/// A tunnel's session, `machine` being reached through `server`, once it was welcomed.
async fn tunnelled(session: &Session, server: &mut Server, tunnel: u64) -> (Session, mpsc::UnboundedReceiver<Event>) {
    let connecting = tokio::spawn({
        let session = session.clone();
        async move { session.connect_through("buildbox", mpsc::unbounded_channel().0).await }
    });
    let id = server.asked(json!({ "OpenTunnel": { "machine": "buildbox", "hello": protocol::hello(&Caller::named("me@phone")) } })).await;
    server.say(json!({ "Response": { "id": id, "result": { "Ok": { "Tunnel": { "tunnel": tunnel } } } } })).await;
    server.say(protocol::tunnelled(tunnel, welcome(Some(PROTOCOL)))).await;
    connecting.await.unwrap().unwrap()
}

#[tokio::test]
async fn a_machine_added_there_is_asked_through_its_tunnel_and_let_go_with_its_session() {
    let (session, _, mut server) = connected().await;
    let (inner, _events) = tunnelled(&session, &mut server, 7).await;
    let listing = tokio::spawn({
        let inner = inner.clone();
        async move { inner.call(calls::list_projects()).await }
    });
    let asked = server.next().await;
    assert_eq!(asked["Tunnel"]["tunnel"], json!(7));
    assert_eq!(asked["Tunnel"]["message"]["Request"]["request"], json!("ListProjects"));
    let id = asked["Tunnel"]["message"]["Request"]["id"].clone();
    server.say(protocol::tunnelled(7, json!({ "Response": { "id": id, "result": { "Ok": { "Projects": [project("api")] } } } }))).await;
    assert_eq!(listing.await.unwrap().unwrap().len(), 1);
    inner.close();
    assert_eq!(server.next().await, protocol::close_tunnel(7));
    assert!(!session.has_ended());
}

#[tokio::test]
async fn a_machine_that_cannot_be_reached_from_there_says_why() {
    let (session, _, mut server) = connected().await;
    let connecting = tokio::spawn({
        let session = session.clone();
        async move { session.connect_through("buildbox", mpsc::unbounded_channel().0).await }
    });
    let id = server.next().await["Request"]["id"].clone();
    server.say(json!({ "Response": { "id": id, "result": { "Ok": { "Tunnel": { "tunnel": 1 } } } } })).await;
    server.say(protocol::tunnel_ended(1, "Permission denied (publickey)".into(), false)).await;
    let refused = connecting.await.unwrap().err().unwrap();
    assert_eq!(refused.to_string(), "Permission denied (publickey)");
}

#[tokio::test]
async fn losing_a_machine_loses_those_reached_through_it() {
    let (session, _, mut server) = connected().await;
    let (_inner, mut events) = tunnelled(&session, &mut server, 1).await;
    session.close();
    assert!(matches!(events.recv().await, Some(Event::Ended(_))));
}

/// The user answers what `ssh` asks there, taking longer than code-code there may to answer.
#[tokio::test(start_paused = true)]
async fn what_ssh_asks_there_is_asked_here_and_waits_for_the_user() {
    let (session, _, mut server) = connected().await;
    let (questions, mut asked) = mpsc::unbounded_channel();
    let connecting = tokio::spawn({
        let session = session.clone();
        async move { session.connect_through("buildbox", questions).await }
    });
    let id = server.next().await["Request"]["id"].clone();
    server.say(json!({ "Response": { "id": id, "result": { "Ok": { "Tunnel": { "tunnel": 3 } } } } })).await;
    server.say(protocol::tunnel_asks(3, "me@buildbox's password: ".into(), true)).await;
    let question = asked.recv().await.unwrap();
    assert_eq!((question.title.as_str(), question.prompt.as_str(), question.secret), ("ssh buildbox", "me@buildbox's password: ", true));
    tokio::time::sleep(HANDSHAKE * 3).await;
    assert!(!connecting.is_finished(), "the machine was given up on while the user typed");
    question.answer(Some("hunter2".into()));
    assert_eq!(server.next().await, protocol::answer_tunnel(3, Some("hunter2".into())));
    server.say(protocol::tunnelled(3, welcome(Some(PROTOCOL)))).await;
    assert!(connecting.await.unwrap().is_ok());
}

#[tokio::test]
async fn a_question_no_one_answers_is_declined() {
    let (session, _, mut server) = connected().await;
    let (questions, mut asked) = mpsc::unbounded_channel();
    let _connecting = tokio::spawn({
        let session = session.clone();
        async move { session.connect_through("buildbox", questions).await }
    });
    let id = server.next().await["Request"]["id"].clone();
    server.say(json!({ "Response": { "id": id, "result": { "Ok": { "Tunnel": { "tunnel": 3 } } } } })).await;
    server.say(protocol::tunnel_asks(3, "me@buildbox's password: ".into(), true)).await;
    drop(asked.recv().await.unwrap());
    assert_eq!(server.next().await, protocol::answer_tunnel(3, None));
}
