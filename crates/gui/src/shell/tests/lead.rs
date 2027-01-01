//! The Lead panel on another machine.

use std::cell::Cell;

use code_code_core::plugin::remote::{Connection, MachineLoad, Opening, RemoteCloseReview, RemoteMachine, RemoteProject, ReviewedClose};
use code_code_core::plugin::view::{Form, FormValues};
use serde_json::Value;
use smol::channel::{Receiver, bounded};

use super::*;

/// A machine that cannot be reached, which counts how often it was asked to connect.
#[derive(Default)]
struct Unreachable {
    connects: Cell<usize>,
}

impl Unreachable {
    fn refused<T>() -> LocalFuture<anyhow::Result<T>> {
        Box::pin(async { anyhow::bail!("no route to host") })
    }
}

impl RemoteMachine for Unreachable {
    fn name(&self) -> String {
        "buildbox".to_owned()
    }

    fn connection(&self) -> Connection {
        Connection::Offline("no route to host".to_owned())
    }

    fn computer(&self) -> Option<String> {
        None
    }

    fn mismatch(&self) -> Option<String> {
        None
    }

    fn load(&self) -> Option<MachineLoad> {
        None
    }

    fn refresh_load(&self) {}

    fn is_refreshing_load(&self) -> bool {
        false
    }

    fn connect(&self) {
        self.connects.set(self.connects.get() + 1);
    }

    fn projects(&self) -> Receiver<Vec<RemoteProject>> {
        bounded(1).1
    }

    fn machines(&self) -> Receiver<Vec<Rc<dyn RemoteMachine>>> {
        bounded(1).1
    }

    fn home(&self) -> Option<PathBuf> {
        None
    }

    fn project_file_openings(&self) -> Vec<Opening> {
        Vec::new()
    }

    fn open_flow(&self, _: Opening) -> Box<dyn Flow> {
        unreachable!("nothing is opened there")
    }

    fn close_project(&self, _: PathBuf, _: bool) -> LocalFuture<anyhow::Result<()>> {
        Self::refused()
    }

    fn review_close(&self, _: PathBuf) -> LocalFuture<anyhow::Result<Option<RemoteCloseReview>>> {
        Self::refused()
    }

    fn close_reviewed(&self, _: u64, _: ReviewedClose) -> LocalFuture<anyhow::Result<()>> {
        Self::refused()
    }

    fn creation_forms(&self) -> Vec<(String, Form)> {
        Vec::new()
    }

    fn test_form(&self, _: String, _: FormValues) -> LocalFuture<anyhow::Result<String>> {
        Self::refused()
    }

    fn create_project(&self, _: String, _: FormValues) -> LocalFuture<anyhow::Result<RemoteProject>> {
        Self::refused()
    }

    fn call_tool(&self, _: String, _: Value) -> LocalFuture<anyhow::Result<Value>> {
        Self::refused()
    }

    fn open_chat(&self) -> LocalFuture<anyhow::Result<ChatLink>> {
        Self::refused()
    }

    fn disconnect(&self) {}

    fn saved(&self) -> Value {
        Value::Null
    }
}

#[gpui_kit::test]
fn the_lead_of_a_machine_out_of_reach_is_connected_again(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let machine = Rc::new(Unreachable::default());
    fixture.ide.update(|ide| {
        ide.add_machine("ssh", machine.clone());
        ide.change_window(|window| window.set_lead_panel_visible(true));
    });
    fixture.wait("reconnect-lead", false, cx);
    let before = machine.connects.get();
    fixture.click("reconnect-lead", cx);
    assert_eq!(machine.connects.get(), before + 1);
    assert!(fixture.shows("reconnect-lead", cx));
}
