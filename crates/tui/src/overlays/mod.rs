//! What opens over the panels: menus, palettes, lists of threads, labels, questions and notices.

mod flow;
mod form;
mod labels;
mod menu;
mod palette;
mod prompt;
mod thread_list;
mod toasts;

pub use flow::Flow;
pub use form::{Control, Form};
pub use labels::Labels;
pub use menu::{Menu, MenuOf};
pub use palette::{Palette, Wanted};
pub use prompt::Prompt;
pub use thread_list::ThreadList;
pub use toasts::Toasts;

pub enum Overlay {
    Menu(Menu),
    Palette(Box<Palette>),
    Threads(ThreadList),
    Form(Box<Form>),
    Labels(Labels),
}
