//! What the command of a test run, or of a search for the tests, printed, on the whole screen, as
//! the desktop's tab of it: it goes on coming while the command prints, and stays at its end
//! unless the user scrolled up.

use std::time::Duration;

use anyhow::Result;
use code_code_core::events::TestRunId;
use code_code_core::workspace::{TestOutputPart, TestOutputRead};
use code_code_document_ui::{change_output, output_editor};
use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::component::v_flex;
use gpui_kit::{AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Task, TestSupportExt as _, Window, div};

use super::{Ask, PhoneScreen, ui};
use crate::machine::Machine;
use crate::phone::colors::Palette;
use crate::tools::{Target, test_runs};

/// How often what was printed since is read.
const POLL: Duration = Duration::from_secs(1);

pub(super) struct TestOutputScreen {
    machine: Entity<Machine>,
    target: Target,
    /// The run, or the search for the tests, that printed it.
    id: TestRunId,
    /// The command that printed it; empty when the user saw none.
    command: String,
    text: Entity<EditorState>,
    read: TestOutputRead,
    error: Option<String>,
    /// Whether the user sees the screen.
    visible: bool,
    /// Reads what was printed since, again and again, while the user sees the screen.
    _reading: Task<()>,
}

impl EventEmitter<Ask> for TestOutputScreen {}

impl PhoneScreen for TestOutputScreen {
    fn set_visible(&mut self, visible: bool, _: &mut Context<Self>) {
        self.visible = visible;
    }
}

impl TestOutputScreen {
    pub(super) fn new(machine: Entity<Machine>, target: Target, id: TestRunId, command: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = cx.new(|cx| output_editor(window, cx));
        let reading = cx.spawn_in(window, async move |this, cx| {
            loop {
                let Ok(asking) = this.update(cx, |screen, cx| screen.visible.then(|| screen.ask(cx))) else {
                    return;
                };
                let goes_on = match asking {
                    Some(asking) => {
                        let part = asking.await;
                        this.update_in(cx, |screen, window, cx| screen.take(part, window, cx)).unwrap_or_default()
                    }
                    None => false,
                };
                if !goes_on {
                    cx.background_executor().timer(POLL).await;
                }
            }
        });
        Self { machine, target, id, command, text, read: TestOutputRead::default(), error: None, visible: false, _reading: reading }
    }

    /// Ask for what was printed since.
    fn ask(&self, cx: &mut Context<Self>) -> impl Future<Output = Result<TestOutputPart>> + use<> {
        let (target, id, from) = (self.target.clone(), self.id, self.read.next_from(self.id));
        self.machine.read(cx).with_session(move |session| test_runs::output(session, target, id, from))
    }

    /// Show `part`, which came; whether there may be more already.
    fn take(&mut self, part: Result<TestOutputPart>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let part = match part {
            Ok(part) => part,
            Err(error) => {
                self.error = Some(format!("{error:#}"));
                cx.notify();
                return false;
            }
        };
        if self.error.take().is_some() {
            cx.notify();
        }
        let goes_on = !part.text.is_empty();
        let change = self.read.take(self.id, part);
        if change.dropped > 0 || goes_on {
            self.text.update(cx, |text, cx| change_output(text, change, window, cx));
            cx.notify();
        }
        goes_on
    }
}

impl Render for TestOutputScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let command = (!self.command.is_empty()).then(|| ui::detail(self.command.clone(), p.muted_foreground).flex_none().px(p.gutter).pb_2().truncate().font_family(p.mono.clone()));
        let error = self.error.clone().map(|error| ui::note(error, p.danger, &p).id("test-output-error").test_support());
        let text = div().id("test-output").test_support().flex_1().min_h_0().child(Editor::new(&self.text).readonly(true).bordered(false).size_full());
        v_flex().size_full().child(ui::header(Some(ui::back(cx)), "Output", None, &p)).children(command).children(error).child(text)
    }
}
