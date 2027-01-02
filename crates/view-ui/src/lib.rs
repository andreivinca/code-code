//! What plugins show beside files, drawn alike by the desktop's window and the phone's: a
//! grid of rows to read, edit and export, or text; the results of a run, a tab each; and
//! the buttons, tabs, icons and colors they are made of. How busy a machine is, the
//! network it is part of, and a project's tests, too.

pub mod buttons;
pub mod colors;
mod export;
pub mod icons;
mod load;
pub mod network;
mod pointer;
mod results;
pub mod tabs;
pub mod test_runs;
mod view;

pub use export::exported;
pub use load::{load_bars, load_part};
pub use pointer::Pointer;
pub use results::{ResultTab, ResultsPanel};
pub use view::{PluginView, PluginViewEvent, ViewSource};
