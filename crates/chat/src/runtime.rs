//! Where the chat's connections run. agent-chat's client and its streams need
//! tokio; the engine runs on its own executor, on one thread, so the chat gets a
//! small runtime beside it for as long as the process lives.

use std::future::Future;
use std::sync::LazyLock;

use tokio::runtime::{Builder, Handle, Runtime};

/// The chat's runtime: two threads are enough to move its frames.
static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| {
    Builder::new_multi_thread().worker_threads(2).thread_name("code-code-chat").enable_all().build().expect("the chat's runtime could not start")
});

/// The chat's runtime, for agent-chat's views to run their connections on.
pub fn handle() -> Handle {
    RUNTIME.handle().clone()
}

/// Run `work` on the chat's runtime; its result comes to whichever executor awaits it.
pub async fn run<T: Send + 'static>(work: impl Future<Output = anyhow::Result<T>> + Send + 'static) -> anyhow::Result<T> {
    RUNTIME.spawn(work).await?
}
