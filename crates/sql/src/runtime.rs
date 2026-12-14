//! Where the connections run. Both drivers need tokio; the engine runs on its own
//! executor, on one thread, so SQL gets a small runtime beside it for as long as the
//! process lives, as the chat does.

use std::future::Future;
use std::sync::LazyLock;

use tokio::runtime::{Builder, Runtime};

/// The connections' runtime: two threads are enough to move their rows.
static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| {
    Builder::new_multi_thread().worker_threads(2).thread_name("code-code-sql").enable_all().build().expect("the SQL runtime could not start")
});

/// Run `work` on the connections' runtime; its result comes to whichever executor awaits it.
pub async fn run<T: Send + 'static>(work: impl Future<Output = anyhow::Result<T>> + Send + 'static) -> anyhow::Result<T> {
    RUNTIME.spawn(work).await?
}
