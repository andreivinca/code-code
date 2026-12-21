//! A client of another machine's code-code that runs no engine of its own: the phone's.
//! It reaches the machine over SSH ([`ssh`]) or any byte stream, watches its
//! projects, browses its folders, runs its tools ([`Session`]) and talks to
//! its agents ([`Session::open_chat`]).

mod chat;
mod session;
pub mod ssh;

pub use session::{Event, NavigationWatch, OutcomeUnknown, Session, TerminalWatch, Welcome};
