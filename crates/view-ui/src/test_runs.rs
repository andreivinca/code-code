//! A project's tests, as the desktop's panel and the phone's page list them: which run shows,
//! its tests in a tree, the marks that say how they went, and what is said of them.

mod list;
mod marks;
mod tree;
mod words;

pub use list::TestList;
pub use marks::{badge, card_fill, count, mark, test_icon, test_mark};
pub use tree::{Branch, Row};
pub use words::{ALL_TESTS, about_test, counted, find_label, finding, free_up_label, nothing_known, place, place_to_choose, run_label, search_failed, without_details, without_tests};
