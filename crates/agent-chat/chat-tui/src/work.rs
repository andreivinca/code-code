//! What the thread shown leaves besides its conversation, which a list in its header has:
//! the files changed where it works, its artifacts, the images its agent's replies show
//! what its agent left running in the background, its subagents and the threads it started,
//! as the desktop's.

use agent_chat_model::artifacts::{Published, ReplyImage, of_thread, reply_images, work_items};
use agent_chat_model::background::listed as background_tasks;
use agent_chat_model::threads::started_threads;
use loft_client::model::ThreadModel;
use loft_protocol::{BackgroundTask, Item, Thread};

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
    /// What its agent left running, but for the subagents.
    pub tasks: Vec<&'a BackgroundTask>,
    /// In the order the thread started them.
    pub subagents: Vec<&'a Item>,
    /// Closed or not, in the order the thread's agent started them.
    pub threads: Vec<&'a Thread>,
}

impl<'a> Work<'a> {
    /// The work of the thread `store` shows.
    pub fn shown(store: &'a Store) -> Self {
        let Some(model) = store.shown_model() else {
            return Self::default();
        };
        let threads = started_threads(store.workspace.threads.iter(), &model.thread.id).into_iter().filter(|thread| store.opens_thread(thread)).collect();
        Self { changed_files: store.git.changed_files, artifacts: of_thread(model), images: reply_images(model), tasks: background_tasks(&model.thread).collect(), subagents: subagents(model), threads }
    }

    /// How many rows list it: the changed files have one together.
    pub fn len(&self) -> usize {
        usize::from(self.changed_files > 0) + self.artifacts.len() + self.images.len() + self.tasks.len() + self.subagents.len() + self.threads.len()
    }
}

fn subagents(model: &ThreadModel) -> Vec<&Item> {
    work_items(model).into_iter().filter(|item| item.parent_id.is_none() && is_subagent(item)).collect()
}
