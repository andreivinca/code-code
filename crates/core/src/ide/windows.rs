//! The UIs of this machine attached to this engine, when it runs as a process of its own:
//! which one the user used last, for what agents ask to be shown and what only a person
//! can answer.

use std::rc::Rc;
use std::time::Duration;

use super::Ide;
use crate::events::{Event, FrontendId};
use crate::plugin::remote::Window;
use crate::runtime;

/// A UI attached to this engine.
#[derive(Clone)]
pub struct AttachedWindow {
    /// Who it is to the engine's workspaces.
    pub frontend: FrontendId,
    pub window: Rc<dyn Window>,
}

impl Ide {
    /// `window`, whose user acts as `frontend`, is attached from now on, in place of the
    /// one it had, and is the one used last.
    pub fn attach_window(&mut self, frontend: FrontendId, window: Rc<dyn Window>) {
        self.windows.retain(|attached| attached.frontend != frontend);
        self.windows.push(AttachedWindow { frontend, window });
    }

    /// The window of `frontend` is gone, however it went.
    pub fn detach_window(&mut self, frontend: FrontendId) {
        self.windows.retain(|attached| attached.frontend != frontend);
        self.end_without_windows();
    }

    /// A UI started this engine, which ends with the last window attached to it
    /// ([`Event::StopRequested`]), or when none attached `within` this time. What is unsaved
    /// then is lost: a UI asks about it before it closes ([`Ide::lost_on_quit`]).
    pub fn end_with_windows(&mut self, within: Duration) {
        self.ends_with_uis = true;
        let this = self.this.clone();
        runtime::spawn(async move {
            runtime::sleep(within).await;
            let _ = this.update(|ide| ide.end_without_windows());
        })
        .detach();
    }

    /// Whether this engine ends with the last window attached to it.
    pub fn ends_with_uis(&self) -> bool {
        self.ends_with_uis
    }

    fn end_without_windows(&self) {
        if self.ends_with_uis && self.windows.is_empty() {
            self.events.emit(Event::StopRequested);
        }
    }

    /// The user looks at the project of this machine at index `ix` in the window of
    /// `frontend`, which is the one used last from now on.
    pub fn shown_in_window(&mut self, frontend: FrontendId, ix: usize) -> anyhow::Result<()> {
        self.windows.sort_by_key(|attached| attached.frontend == frontend);
        if self.active() == Some(ix) {
            return Ok(());
        }
        self.activate(ix)
    }

    /// The window with a tool called `tool` that the user used last.
    pub fn window_with(&self, tool: &str) -> Option<&AttachedWindow> {
        self.windows.iter().rev().find(|attached| attached.window.tools().iter().any(|name| name == tool))
    }

    /// The window the user used last, of those attached.
    pub fn window_in_front(&self) -> Option<&AttachedWindow> {
        self.windows.last()
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use serde_json::Value;

    use crate::Ide;
    use crate::events::{Event, FrontendId};
    use crate::ide::ProjectRef;
    use crate::plugin::Plugins;
    use crate::plugin::remote::Window;
    use crate::runtime::{self, LocalFuture, Model};

    /// A window that shows nothing.
    struct Blank;

    impl Window for Blank {
        fn tools(&self) -> Vec<String> {
            Vec::new()
        }

        fn call(&self, _: String, _: Value) -> LocalFuture<anyhow::Result<Value>> {
            Box::pin(async { Ok(Value::Null) })
        }

        fn show(&self, _: ProjectRef, _: Option<String>) -> LocalFuture<anyhow::Result<()>> {
            Box::pin(async { Ok(()) })
        }

        fn open_file(&self, _: ProjectRef, _: Value) -> LocalFuture<anyhow::Result<Value>> {
            Box::pin(async { Ok(Value::Null) })
        }
    }

    fn engine() -> (Model<Ide>, smol::channel::Receiver<Event>) {
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let events = ide.read().events().subscribe();
        (ide, events)
    }

    fn stops(events: &smol::channel::Receiver<Event>) -> bool {
        std::iter::from_fn(|| events.try_recv().ok()).any(|event| matches!(event, Event::StopRequested))
    }

    #[test]
    fn an_engine_a_ui_started_ends_with_the_last_window() {
        let (ide, events) = engine();
        let (first, second) = (FrontendId::next(), FrontendId::next());
        runtime::block_on(async {
            ide.update(|ide| ide.end_with_windows(Duration::from_millis(20)));
            ide.update(|ide| ide.attach_window(first, Rc::new(Blank)));
            ide.update(|ide| ide.attach_window(second, Rc::new(Blank)));
            runtime::sleep(Duration::from_millis(60)).await;
            assert!(!stops(&events), "it ended with windows attached");

            ide.update(|ide| ide.attach_window(first, Rc::new(Blank)));
            ide.update(|ide| ide.detach_window(first));
            assert!(!stops(&events), "it ended with a window still attached");
            ide.update(|ide| ide.detach_window(second));
            assert!(stops(&events));
        });
    }

    #[test]
    fn an_engine_a_ui_started_ends_when_no_window_comes() {
        let (ide, events) = engine();
        runtime::block_on(async {
            ide.update(|ide| ide.end_with_windows(Duration::from_millis(20)));
            assert!(!stops(&events));
            let deadline = Instant::now() + Duration::from_secs(20);
            while !stops(&events) {
                assert!(Instant::now() < deadline, "it went on without windows");
                runtime::sleep(Duration::from_millis(10)).await;
            }
        });
    }

    #[test]
    fn an_engine_started_on_its_own_goes_on_without_windows() {
        let (ide, events) = engine();
        let window = FrontendId::next();
        ide.update(|ide| ide.attach_window(window, Rc::new(Blank)));
        ide.update(|ide| ide.detach_window(window));
        assert!(!stops(&events));
    }
}
