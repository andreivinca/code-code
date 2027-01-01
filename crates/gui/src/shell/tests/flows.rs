//! What the window asks in a palette of its own: a remote plugin's steps, a folder.

use super::*;

/// A remote plugin's flow whose first step comes when the test sends it.
struct Steps {
    coming: smol::channel::Receiver<FlowStep>,
    answers: Rc<RefCell<Vec<FlowAnswer>>>,
}

impl Steps {
    fn new(coming: smol::channel::Receiver<FlowStep>) -> Self {
        Self { coming, answers: Rc::default() }
    }
}

impl Flow for Steps {
    fn start(&self) -> LocalFuture<FlowStep> {
        let steps = self.coming.clone();
        Box::pin(async move { steps.recv().await.unwrap() })
    }

    fn answer(&self, answer: FlowAnswer) -> LocalFuture<FlowStep> {
        self.answers.borrow_mut().push(answer);
        self.start()
    }
}

#[gpui_kit::test]
fn a_flow_goes_on_over_the_project_switched_to_and_keeps_the_keyboard(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (steps, coming) = smol::channel::unbounded();
    let (chosen, choice) = smol::channel::bounded(1);
    cx.update_window(fixture.window, |_, window, cx| {
        fixture.shell.update(cx, |shell, cx| shell.run_flow(Some(("remote", Box::new(Steps::new(coming)))), Some(chosen), window, cx));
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
        fixture.shell.update(cx, |shell, cx| shell.run_flow(Some(("remote", Box::new(Steps::new(coming)))), Some(chosen), window, cx));
    })
    .unwrap();
    let pick = Pick { placeholder: "Folder".into(), items: Vec::new(), typed: None, working: String::new(), query: String::new(), title: None };
    steps.try_send(FlowStep::Pick(pick)).unwrap();
    assert!(fixture.shows("flow-palette", cx));
    cx.update_window(fixture.window, |_, window, cx| window.press("escape", cx)).unwrap();
    assert!(!fixture.shows("flow-palette", cx));
    assert!(choice.is_closed(), "whoever asked for the folder hears that none was chosen");
}

#[gpui_kit::test]
fn a_text_a_flow_asks_for_is_typed_in_a_box_without_a_list(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (steps, coming) = smol::channel::unbounded();
    let flow = Steps::new(coming);
    let answers = flow.answers.clone();
    cx.update_window(fixture.window, |_, window, cx| {
        fixture.shell.update(cx, |shell, cx| shell.run_flow(Some(("remote", Box::new(flow))), None, window, cx));
    })
    .unwrap();
    steps.try_send(FlowStep::Ask(TextQuestion { prompt: "Name of the new folder in /srv".into(), working: "Creating the folder...".into() })).unwrap();
    assert!(fixture.shows("question-palette", cx));
    cx.update_window(fixture.window, |_, window, cx| window.input("work", cx)).unwrap();
    cx.update_window(fixture.window, |_, window, cx| window.press("enter", cx)).unwrap();
    assert!(matches!(answers.borrow().as_slice(), [FlowAnswer::Typed(name)] if name == "work"));
    assert!(fixture.shows("flow-palette", cx), "the flow goes on");
    steps.try_send(FlowStep::Chosen(PathBuf::from("/srv/work"))).unwrap();
    cx.run_until_parked();
    assert!(!fixture.shows("flow-palette", cx));
}
