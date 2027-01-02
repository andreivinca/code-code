//! The chat's view in a terminal: a thread's conversation, what its agent asks, and the
//! composer, in the area it is given. It follows the desktop's (`agent-chat-ui`) and shares
//! its rules (`agent-chat-model`); it knows nothing of projects or panels, and asks whoever
//! shows it for what is outside it ([`StoreEvent`]).

mod action;
mod ask;
pub mod branches;
mod chat;
mod composer;
mod place;
mod popup;
mod store;
mod transcript;
mod usage;
mod work;

pub use action::{Action, PopupOf};
pub use chat::Chat;
pub use popup::{NO_THREADS, RING_TURNS, dot, dot_of, lead_mark};
pub use agent_chat_connect::Where;
pub use store::{ChatDefaults, ConnState, Conversation, Delivery, Kept, News, Outgoing, ShownGit, Store, StoreEvent};

/// Draws the chat; what its clicks do is an [`Action`].
type Painter<'a> = code_code_tui_kit::Painter<'a, Action>;
