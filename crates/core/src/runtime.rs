//! Where the engine runs: one thread holds the engine's state and runs its tasks.
//!
//! The thread that creates an [`crate::Ide`] is the engine's thread. Its tasks run
//! while the host drives them with [`run`]: the desktop app from its UI loop, the
//! headless service with [`block_on`]. Blocking work goes to [`background`] threads.
//!
//! State the tasks change lives in [`Model`]s. A task holds a [`WeakModel`] across
//! its awaits and updates the model in between, so the state is never borrowed
//! while a task waits.

use std::cell::{Ref, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::{Rc, Weak};
use std::time::Duration;

use smol::LocalExecutor;

pub use smol::Task;

/// A future of the engine's thread.
pub type LocalFuture<T> = Pin<Box<dyn Future<Output = T>>>;

thread_local! {
    static EXECUTOR: Rc<LocalExecutor<'static>> = Rc::new(LocalExecutor::new());
}

/// Run `future` on the engine's thread. The task ends when dropped, unless detached.
pub fn spawn<T: 'static>(future: impl Future<Output = T> + 'static) -> Task<T> {
    EXECUTOR.with(|executor| executor.spawn(future))
}

/// Run blocking work (file scans, `git`, process launches) on a thread pool.
pub fn background<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Task<T> {
    smol::unblock(work)
}

/// Wait for `duration` without blocking the engine's thread.
pub async fn sleep(duration: Duration) {
    smol::Timer::after(duration).await;
}

/// Drive the engine's tasks until `future` completes. A host runs this on the
/// engine's thread, inside its own event loop.
pub async fn run<T>(future: impl Future<Output = T>) -> T {
    let executor = EXECUTOR.with(Rc::clone);
    executor.run(future).await
}

/// Block the current thread, running the engine's tasks, until `future` completes.
pub fn block_on<T>(future: impl Future<Output = T>) -> T {
    smol::block_on(run(future))
}

/// State shared by the engine, its tasks and the frontends, on the engine's thread.
pub struct Model<T>(Rc<RefCell<T>>);

impl<T> Model<T> {
    pub fn new(value: T) -> Self {
        Self(Rc::new(RefCell::new(value)))
    }

    /// A model whose value keeps a weak handle to itself, to spawn tasks that update it.
    pub fn new_cyclic(value: impl FnOnce(WeakModel<T>) -> T) -> Self {
        Self(Rc::new_cyclic(|weak| RefCell::new(value(WeakModel(weak.clone())))))
    }

    pub fn read(&self) -> Ref<'_, T> {
        self.0.borrow()
    }

    pub fn update<R>(&self, update: impl FnOnce(&mut T) -> R) -> R {
        update(&mut self.0.borrow_mut())
    }

    pub fn downgrade(&self) -> WeakModel<T> {
        WeakModel(Rc::downgrade(&self.0))
    }
}

impl<T> Clone for Model<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> PartialEq for Model<T> {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// A handle to a [`Model`] that does not keep it alive.
pub struct WeakModel<T>(Weak<RefCell<T>>);

impl<T> WeakModel<T> {
    pub fn upgrade(&self) -> Option<Model<T>> {
        self.0.upgrade().map(Model)
    }

    /// Update the model, or fail when it is gone.
    pub fn update<R>(&self, update: impl FnOnce(&mut T) -> R) -> anyhow::Result<R> {
        let model = self.upgrade().ok_or_else(|| anyhow::anyhow!("The model was released"))?;
        Ok(model.update(update))
    }

    /// Read the model, or fail when it is gone.
    pub fn read_with<R>(&self, read: impl FnOnce(&T) -> R) -> anyhow::Result<R> {
        let model = self.upgrade().ok_or_else(|| anyhow::anyhow!("The model was released"))?;
        let value = read(&model.read());
        Ok(value)
    }
}

impl<T> Clone for WeakModel<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{Model, background, block_on, sleep, spawn};

    #[test]
    fn tasks_update_models_between_awaits() {
        let model = Model::new(0);
        let weak = model.downgrade();
        let task = spawn(async move {
            let value = background(|| 41).await;
            sleep(Duration::from_millis(1)).await;
            weak.update(|v| *v = value + 1).unwrap();
        });
        block_on(task);
        assert_eq!(*model.read(), 42);
    }

    #[test]
    fn released_models_fail_to_update() {
        let weak = Model::new(1).downgrade();
        assert!(weak.update(|v| *v += 1).is_err());
    }
}
