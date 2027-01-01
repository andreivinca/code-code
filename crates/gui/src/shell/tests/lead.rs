//! The Lead panel on another machine, and the menu of such a machine's row.

use std::cell::{Cell, RefCell};

use code_code_core::ide::ProjectsView;
use code_code_core::plugin::remote::{Connection, MachineChange, MachineLoad, Opening, RemoteCloseReview, RemoteMachine, RemoteProject, ReviewedClose};
use code_code_core::plugin::view::{Form, FormValues};
use serde_json::Value;
use smol::channel::{Receiver, bounded};

use super::*;

/// A machine of which only the connection is there, which counts how often it was asked to
/// connect and keeps the changes of its machines asked of it.
struct Stub {
    name: &'static str,
    connection: RefCell<Connection>,
    connects: Cell<usize>,
    changes: RefCell<Vec<MachineChange>>,
}

impl Stub {
    fn new(name: &'static str, connection: Connection) -> Rc<Self> {
        Rc::new(Self { name, connection: RefCell::new(connection), connects: Cell::default(), changes: RefCell::default() })
    }

    fn refused<T>() -> LocalFuture<anyhow::Result<T>> {
        Box::pin(async { anyhow::bail!("no route to host") })
    }
}

impl RemoteMachine for Stub {
    fn name(&self) -> String {
        self.name.to_owned()
    }

    fn connection(&self) -> Connection {
        self.connection.borrow().clone()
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

    fn change_machines(&self, change: MachineChange) -> LocalFuture<anyhow::Result<()>> {
        self.changes.borrow_mut().push(change);
        Box::pin(async { Ok(()) })
    }

    fn disconnect(&self) {
        self.connection.replace(Connection::Idle);
    }

    fn forget(&self) {}

    fn saved(&self) -> Value {
        Value::Null
    }
}

#[gpui_kit::test]
fn the_lead_of_a_machine_out_of_reach_is_connected_again(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let machine = Stub::new("buildbox", Connection::Offline("no route to host".to_owned()));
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

#[gpui_kit::test]
fn the_row_of_a_machine_says_while_it_is_being_connected_to(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let machine = Stub::new("buildbox", Connection::Connecting);
    fixture.ide.update(|ide| {
        ide.add_machine("ssh", machine.clone());
        ide.show_lead(None).unwrap();
    });
    let says = |cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, _| window.find("beside-buildbox").label().map(str::to_owned)).unwrap();
    fixture.wait("beside-buildbox", false, cx);
    assert_eq!(says(cx).as_deref(), Some("Connecting…"));
    machine.connection.replace(Connection::Online);
    fixture.ide.update(|ide| ide.show_lead(None)).unwrap();
    cx.run_until_parked();
    cx.update_window(fixture.window, |_, window, cx| window.render_frame(cx)).unwrap();
    assert_ne!(says(cx).as_deref(), Some("Connecting…"));
}

/// Right click the row of the machine added as `name` and choose the item `ix` of its menu.
fn choose_on_row(fixture: &Fixture, name: &str, ix: usize, cx: &mut TestAppContext) {
    let row = format!("machine-{name}");
    fixture.wait(row.clone(), false, cx);
    cx.update_window(fixture.window, |_, window, cx| window.right_click(row, cx)).unwrap();
    fixture.wait("popup-menu", false, cx);
    cx.update_window(fixture.window, |_, window, cx| window.within("popup-menu").click(ix, cx)).unwrap();
    cx.run_until_parked();
}

/// A machine another one added has the menu of one added here: Edit, Disconnect while it is
/// connected, and Remove, which the machine that added it does.
#[gpui_kit::test]
fn the_menu_of_a_machine_works_however_far_it_is(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (through, nested) = (Stub::new("workpc", Connection::Online), Stub::new("workpc/buildbox", Connection::Online));
    fixture.ide.update(|ide| {
        ide.add_machine("ssh", through.clone());
        ide.add_machine("ssh", nested.clone());
        ide.show_lead(None).unwrap();
        ide.set_projects_view(ProjectsView { expanded: vec!["workpc".to_owned()], ..ProjectsView::default() });
    });
    choose_on_row(&fixture, "workpc/buildbox", 1, cx);
    assert_eq!((nested.connection(), through.connection()), (Connection::Idle, Connection::Online));
    assert!(fixture.shows("machine-workpc/buildbox", cx), "a machine disconnected from left the list");

    choose_on_row(&fixture, "workpc/buildbox", 1, cx);
    assert_eq!(*through.changes.borrow(), [MachineChange::Remove { name: "buildbox".to_owned() }]);
    fixture.wait("machine-workpc/buildbox", true, cx);
}
