//! code-code on phones ([docs/mobile.md](../../../docs/mobile.md)): the
//! machines the phone reaches over SSH ([`machine`]), their projects and
//! folders, and the chat shared with the desktop (`agent-chat-ui`) with
//! their agents, on a phone's screens ([`phone`]). A scripted machine
//! inside the app plays a computer, to try it all without one: `scripted`,
//! in the tests and with the `preview` feature.

pub mod app;
pub mod assets;
pub mod chats;
pub mod fleet;
pub mod fonts;
pub mod keyboard;
mod kept;
pub mod machine;
pub mod pages;
pub mod phone;
pub mod profiles;
#[cfg(any(test, feature = "preview"))]
pub mod scripted;
pub mod secrets;
pub mod tools;
