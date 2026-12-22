//! What the window asks in a palette of its own: a remote plugin's steps, a folder.

use super::*;

/// A remote plugin's flow whose first step comes when the test sends it.
struct Steps(smol::channel::Receiver<FlowStep>);

impl Flow for Steps {
    fn start(&self) -> LocalFuture<FlowStep> {
        let steps = self.0.clone();
        Box::pin(async move { steps.recv().await.unwrap() })
    }

    fn answer(&self, _: FlowAnswer) -> LocalFuture<FlowStep> {
        self.start()
    }
}

#[gpui_kit::test]
fn a_flow_goes_on_over_the_project_switched_to_and_keeps_the_keyboard(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (steps, coming) = smol::channel::unbounded();
    let (chosen, choice) = smol::channel::bounded(1);
    cx.update_window(fixture.window, |_, window, cx| {
        fixture.shell.update(cx, |shell, cx| shell.run_flow(Some(("remote", Box::new(Steps(coming)))), Some(chosen), window, cx));
    })
    .unwrap();
    assert!(fixture.shows("flow-palette", cx));
    let notes = cx.update(|_| fixture.ide.read().index_of(&Fixture::owner(&fixture.notes)).unwrap());
    cx.update_window(fixture.window, |_, window, cx| window.press(&format!("alt-{}", notes + 1), cx)).unwrap();
    fixture.until("the other project shows", cx, |this, _| this.shown_dir().as_ref() == Some(&this.notes));
    assert!(fixture.shows("flow-palette", cx));
    let pick = Pick { placeholder: "Folder".into(), items: Vec::new(), typed: Some("Open {}".into()), working: "Opening...".into(), query: String::new(), title: None };
    steps.try_send(FlowStep::Pick(pick)).unwrap();
    cx.run_until_parked();
    cx.update_window(fixture.window, |_, window, cx| window.input("work", cx)).unwrap();
    cx.update_window(fixture.window, |_, window, cx| window.press("enter", cx)).unwrap();
    steps.try_send(FlowStep::Chosen(PathBuf::from("/srv/work"))).unwrap();
    fixture.until("the folder typed is chosen", cx, |_, _| choice.len() == 1);
    assert_eq!(choice.try_recv(), Ok(PathBuf::from("/srv/work")));
    assert!(!fixture.shows("flow-palette", cx));
}

#[gpui_kit::test]
fn a_folder_choice_closed_without_one_is_answered(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (steps, coming) = smol::channel::unbounded();
    let (chosen, choice) = smol::channel::bounded::<PathBuf>(1);
    cx.update_window(fixture.window, |_, window, cx| {
        fixture.shell.update(cx, |shell, cx| shell.run_flow(Some(("remote", Box::new(Steps(coming)))), Some(chosen), window, cx));
    })
    .unwrap();
    let pick = Pick { placeholder: "Folder".into(), items: Vec::new(), typed: None, working: String::new(), query: String::new(), title: None };
    steps.try_send(FlowStep::Pick(pick)).unwrap();
    assert!(fixture.shows("flow-palette", cx));
    cx.update_window(fixture.window, |_, window, cx| window.press("escape", cx)).unwrap();
    assert!(!fixture.shows("flow-palette", cx));
    assert!(choice.is_closed(), "whoever asked for the folder hears that none was chosen");
}
