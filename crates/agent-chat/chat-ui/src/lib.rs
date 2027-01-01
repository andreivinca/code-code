//! The chat's GPUI views, taken from Agentloft's `loft-ui`: the thread's
//! timeline (`items.rs`), its approvals and questions (`ask.rs`) and what
//! they need, embedded in the desktop and phone (`chat.rs`). All state comes from
//! `agent-chat-host` through [`store::AppStore`].

pub mod active;
pub mod agent_choice;
mod artifacts;
mod ask;
pub mod assets;
// Copied from Agentloft with little or no change: the parts only its full app
// uses stay, so taking a newer version stays a copy.
#[allow(dead_code)]
mod attachments;
pub mod brand;
pub mod chat;
pub mod closing;
mod completion;
mod file_icons;
mod file_links;
pub mod host;
// Copied from Agentloft with little or no change: the parts only its full app
// uses stay, so taking a newer version stays a copy.
#[allow(dead_code)]
pub mod image_preview;
// Copied from Agentloft with little or no change: the parts only its full app
// uses stay, so taking a newer version stays a copy.
#[allow(dead_code)]
mod info_cards;
// Copied from Agentloft with little or no change: the parts only its full app
// uses stay, so taking a newer version stays a copy.
#[allow(dead_code)]
mod items;
pub mod keymap;
pub mod layout;
mod model_picker;
pub mod outbox;
pub mod panel;
pub mod project_threads;
// Copied from Agentloft with little or no change: the parts only its full app
// uses stay, so taking a newer version stays a copy.
#[allow(dead_code)]
mod press;
pub mod renaming;
mod shell_highlight;
pub mod spinner;
pub mod test_run;
// Copied from Agentloft with little or no change: the parts only its full app
// uses stay, so taking a newer version stays a copy.
#[allow(dead_code)]
pub mod store;
pub mod theme;
// Copied from Agentloft with little or no change: the parts only its full app
// uses stay, so taking a newer version stays a copy.
#[allow(dead_code)]
mod thread_ref;
mod usage;
mod view;
pub mod windows;
mod work_in;
pub mod workspace;

pub use attachments::MAX_ATTACHMENT_BYTES;
