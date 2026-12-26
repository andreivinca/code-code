//! What the thread shown leaves besides its conversation, which a list in its header has:
//! the files changed where it works, its artifacts, the images its agent's replies show
//! and its subagents, as the desktop's.

use agent_chat_model::artifacts::{Published, ReplyImage, of_thread, reply_images, work_items};
use loft_client::model::ThreadModel;
use loft_protocol::Item;

use crate::store::Store;
use crate::transcript::is_subagent;

#[derive(Default)]
pub struct Work<'a> {
    /// How many files are changed.
    pub changed_files: usize,
    /// Newest first.
    pub artifacts: Vec<Published>,
    /// Newest first.
    pub images: Vec<ReplyImage>,
    /// In the order the thread started them.
    pub subagents: Vec<&'a Item>,
}

impl<'a> Work<'a> {
    /// The work of the thread `store` shows.
    pub fn shown(store: &'a Store) -> Self {
        let Some(model) = store.shown_model() else {
            return Self::default();
        };
        Self { changed_files: store.git.changed_files, artifacts: of_thread(model), images: reply_images(model), subagents: subagents(model) }
    }

    /// How many rows list it: the changed files have one together.
    pub fn len(&self) -> usize {
        usize::from(self.changed_files > 0) + self.artifacts.len() + self.images.len() + self.subagents.len()
    }
}

fn subagents(model: &ThreadModel) -> Vec<&Item> {
    work_items(model).into_iter().filter(|item| item.parent_id.is_none() && is_subagent(item)).collect()
}
