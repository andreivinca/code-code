//! A client of another machine's code-code that runs no engine of its own: the phone's.
//! It reaches the machine over SSH ([`ssh`]) or any byte stream, watches its
//! projects, browses its folders, runs its tools ([`Session::call`], [`calls`]) and
//! talks to its agents ([`Session::open_chat`]), and so the machines that
//! machine added, through it ([`Session::connect_through`]).

mod chat;
mod session;
pub mod ssh;
mod tunnel;

pub use code_code_remote_protocol::calls;
pub use session::{Event, NavigationWatch, OutcomeUnknown, Session, TerminalWatch, TurnedAway};
