//! What a document's tab shows, by the kind of its file: its editor with what is drawn in
//! it (`editors.rs`, `code_lens.rs`), a picture (`image_tab.rs`), the details of a test (`test_tab.rs`),
//! the output of the tests (`output_tab.rs`), or a file with a header
//! over it (`markdown_preview.rs`, `web_page.rs`).

mod code_lens;
mod editors;
mod image_tab;
mod markdown_preview;
mod output_tab;
mod test_tab;
mod web_page;

pub(super) use editors::{DocView, Editors};
pub(super) use image_tab::Picture;
pub(crate) use web_page::page_to_open;
