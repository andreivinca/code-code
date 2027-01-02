//! What two code-codes say to each other: the machine whose window shows a project
//! (the client) and the machine the project runs on (the server); the phone is a
//! client too. Messages are JSON framed by a `Content-Length` header, as the debugger
//! and the language server send them: [`read`] and [`write()`] take them on blocking
//! streams, a [`codec::Codec`] on async ones. An attached workspace travels as
//! [`WorkspaceUpdate`]s, its texts and screens as their changes ([`text`], [`screen`]).
//! A code-code reaches another one over SSH by its port, read from its [`endpoint`]
//! file, or by running it as the relay ([`RELAY_ARG`]), in the words of that
//! machine's [`shell`].

pub mod calls;
pub mod codec;
pub mod endpoint;
pub mod files;
pub mod machines;
mod messages;
pub mod screen;
pub mod shell;
pub mod test_files;
pub mod text;
mod version;
mod wire;
mod workspace;

pub use messages::{
    ClientMessage, Entry, Hello, Listing, Request, Response, ServerMessage, Welcome, WindowCall, answer_tunnel, chat, chat_ended, chat_frame, close_chat, close_tunnel, hello, passed_on, tunnel, tunnel_asks,
    tunnel_ended, tunnelled,
};
pub use version::{MACHINE_LOAD, OWN_UIS, PRIVATE_EDITORS, PROTOCOL, Peer, TERMINAL_WATCH, THREADS, TUNNEL_QUESTIONS};
pub use wire::{decode, encode, read, request_id, response_id, write, write_all};
pub use workspace::{RowInfos, WorkspaceData, WorkspaceUpdate, shown_screens};

/// The program SSH runs on another machine, unless told where code-code is there.
pub const DEFAULT_PROGRAM: &str = "code-code";

/// The argument that makes code-code the relay: what SSH runs on another machine
/// ([`DEFAULT_PROGRAM`] with it), which passes the connection on to the code-code
/// running there, starting one when none is.
pub const RELAY_ARG: &str = "--remote-stdio";

#[cfg(test)]
mod tests {
    use bytes::BytesMut;
    use serde_json::json;
    use tokio_util::codec::{Decoder as _, Encoder as _};

    use code_code_core::plugin::remote::Caller;

    use super::codec::Codec;
    use super::{ClientMessage, Hello, Peer, Request, Response, ServerMessage, chat, chat_frame, decode, encode, hello, passed_on, read, request_id, write};

    #[test]
    fn a_request_keeps_its_id_when_the_rest_cannot_be_read() {
        let known = encode(&ClientMessage::Request { id: 7, request: Request::ListProjects }).unwrap();
        assert_eq!(request_id(&known), Some(7));
        let newer = json!({ "Request": { "id": 8, "request": { "NotKnownYet": { "path": "/" } } } });
        assert!(decode::<ClientMessage>(newer.clone()).is_err());
        assert_eq!(request_id(&newer), Some(8));
        assert_eq!(request_id(&hello(&Caller::named("me@workpc"))), None);
    }

    #[test]
    fn a_chats_frames_travel_as_they_were_said() {
        let frame = r#"{"type":"hello","text":"two\nlines"}"#.to_string();
        let Ok(ClientMessage::Chat { chat: 3, frame: said }) = decode(chat(3, frame.clone())) else {
            panic!("a client's chat frame did not read back");
        };
        assert_eq!(said, frame);
        let Ok(ServerMessage::ChatFrame { chat: 3, frame: heard }) = decode(chat_frame(3, frame.clone())) else {
            panic!("a host's chat frame did not read back");
        };
        assert_eq!(heard, frame);
        assert_eq!(request_id(&encode(&ClientMessage::Request { id: 9, request: Request::OpenChat }).unwrap()), Some(9));
    }

    #[test]
    fn who_a_code_code_is_reads_as_it_always_did() {
        assert_eq!(hello(&Caller::named("me@workpc")), json!({ "Hello": { "version": Peer::this().version, "protocol": super::PROTOCOL, "computer": "me@workpc" } }));
        let oldest = json!({ "Welcome": { "version": "0.0.5", "frontend": 7 } });
        let Ok(ServerMessage::Welcome(welcome)) = decode(oldest) else {
            panic!("the welcome of a code-code older than most of its fields did not read");
        };
        assert_eq!((welcome.peer.version.as_str(), welcome.peer.protocol, welcome.computer.as_str()), ("0.0.5", None, ""));
        let said = encode(&ServerMessage::Welcome(welcome)).unwrap();
        assert_eq!((&said["Welcome"]["version"], &said["Welcome"]["frontend"]), (&json!("0.0.5"), &json!(7)));
    }

    #[test]
    fn a_hello_passed_on_says_through_whom() {
        let laptop = Caller { identity: Some("laptop".into()), ..Caller::named("me@laptop") };
        let Ok(ClientMessage::Hello(Hello { caller, through, .. })) = decode(passed_on(hello(&laptop), "me@workpc")) else {
            panic!("the hello passed on did not read");
        };
        assert_eq!((caller, through.as_deref()), (laptop, Some("me@workpc")));
    }

    #[test]
    fn code_codes_from_before_clients_named_their_computer_still_meet() {
        let Ok(ClientMessage::Hello(Hello { peer, caller, through: None })) = decode(json!({ "Hello": { "version": "0.0.34", "protocol": 3 } })) else {
            panic!("the hello of a code-code that names no computer did not read");
        };
        assert_eq!((peer.version.as_str(), peer.protocol, caller.computer.as_str()), ("0.0.34", Some(3), ""));
        let read_there: Peer = decode(hello(&Caller::named("me@workpc"))["Hello"].take()).unwrap();
        assert_eq!(read_there, Peer::this());
    }

    #[test]
    fn a_threads_workspace_is_attached_as_of_its_revision() {
        let asked = json!({ "Request": { "id": 4, "request": { "AttachThread": { "project_path": "/src/shop", "thread_id": "t1", "expected_revision": 3 } } } });
        let Ok(message @ ClientMessage::Request { request: Request::AttachThread { expected_revision: 3, .. }, .. }) = decode(asked.clone()) else {
            panic!("an attach of a thread's workspace did not read");
        };
        assert_eq!(encode(&message).unwrap(), asked);

        let answered = json!({ "Response": { "id": 4, "result": { "Ok": { "Attached": { "workspace": 12 } } } } });
        let Ok(ServerMessage::Response { result: Ok(Response::Attached { revision, .. }), .. }) = decode(answered) else {
            panic!("an attached response without a revision did not read");
        };
        assert_eq!(revision, None);
    }

    #[test]
    fn async_frames_are_the_blocking_ones() {
        let message = json!({ "Projects": [{ "name": "naïve", "path": "/a b" }] });
        let mut written = Vec::new();
        write(&mut written, &message).unwrap();
        let mut bytes = BytesMut::from(written.as_slice());
        assert_eq!(Codec::default().decode(&mut bytes).unwrap(), Some(message.clone()));

        let mut bytes = BytesMut::new();
        Codec::default().encode(message.clone(), &mut bytes).unwrap();
        assert_eq!(read(&mut bytes.as_ref()).unwrap(), Some(message));
    }

    #[cfg(unix)]
    #[test]
    fn a_path_that_is_not_unicode_cannot_be_sent() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        use std::path::PathBuf;

        let path = PathBuf::from(OsStr::from_bytes(b"/tmp/\xff"));
        assert!(encode(&ClientMessage::Request { id: 1, request: Request::CloseProject { path, discard: false } }).is_err());
    }
}
