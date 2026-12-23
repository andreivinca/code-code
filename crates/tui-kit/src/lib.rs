//! What draws in a terminal, shared by the terminal UI's window and its chat: painting
//! cells, lists, fields, the places a click finds, colored code and Markdown, in the
//! desktop's colors. Nothing here knows about projects, documents or chats.

mod buffer;
mod choices;
pub mod console;
pub mod highlight;
mod hits;
mod list;
pub mod markdown;
mod painter;
pub mod text;
mod text_field;
pub mod theme;

pub use buffer::{Buffer, Motion, Place, Replaced};
pub use choices::{Choice, ChoiceList};
pub use hits::Hits;
pub use list::ListState;
pub use painter::Painter;
pub use text_field::TextField;
