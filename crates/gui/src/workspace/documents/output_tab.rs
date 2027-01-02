//! The tab with what the command of a test run or of a search for the tests printed, under that
//! command. Its text comes from the workspace, which may be on another machine, in parts, and goes
//! on coming while the command prints: the tab stays at its end unless the user scrolled up.

use code_code_core::events::{DocumentId, TestRunId};
use code_code_core::handle::WorkspaceHandle;
use code_code_core::workspace::{Reply, TestOutput, TestOutputRead};
use code_code_document_ui::{change_output, output_editor};
use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::*;

use crate::workspace::WorkspaceView;

/// What the tab shows of an output.
pub(in crate::workspace) struct OutputView {
    text: Entity<EditorState>,
    read: TestOutputRead,
}

impl OutputView {
    pub(super) fn new(window: &mut Window, cx: &mut Context<WorkspaceView>) -> Self {
        Self { text: cx.new(|cx| output_editor(window, cx)), read: TestOutputRead::default() }
    }

    pub(in crate::workspace) fn editor(&self) -> &Entity<EditorState> {
        &self.text
    }

    /// Ask the workspace for what the tab of document `id` lacks of `output`, if anything, and show
    /// it once it comes.
    pub(super) fn read_more(&mut self, model: &WorkspaceHandle, id: DocumentId, output: &TestOutput, window: &mut Window, cx: &mut Context<WorkspaceView>) {
        let Some(command) = self.read.ask(output) else {
            return;
        };
        let (run, request) = (output.id, model.send(command));
        cx.spawn_in(window, async move |this, cx| {
            let answer = request.await;
            let _ = this.update_in(cx, |this, window, cx| this.take_output(id, run, answer, window, cx));
        })
        .detach();
    }

    /// Show `answer`, a part of the output of `run`; whether it was one.
    fn take(&mut self, run: TestRunId, answer: anyhow::Result<Reply>, window: &mut Window, cx: &mut App) -> bool {
        let Ok(Reply::TestOutput(part)) = answer else {
            self.read.failed();
            return false;
        };
        let change = self.read.take(run, part);
        self.text.update(cx, |text, cx| change_output(text, change, window, cx));
        true
    }
}

impl WorkspaceView {
    /// Show in the tab of document `id` the part of the output of `run` that came, and ask for the
    /// one after it.
    fn take_output(&mut self, id: DocumentId, run: TestRunId, answer: anyhow::Result<Reply>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.editors.output_mut(id) else {
            return;
        };
        if !view.take(run, answer, window, cx) {
            return;
        }
        let output = self.model.read().document(id).and_then(|doc| doc.test_output().cloned());
        if let Some(output) = output {
            view.read_more(&self.model, id, &output, window, cx);
        }
        cx.notify();
    }

    /// The output in `view`, under the command that printed it, as document `id` has it.
    pub(in crate::workspace) fn render_output(&self, id: DocumentId, view: &OutputView, cx: &App) -> Div {
        let command = self.model.read().document(id).and_then(|doc| Some(doc.test_output()?.command.clone())).unwrap_or_default();
        v_flex()
            .size_full()
            .child(
                div()
                    .id("test-output-command")
                    .test_support()
                    .flex_none()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .truncate()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(command),
            )
            .child(div().id("test-output").test_support().flex_1().min_h_0().child(Editor::new(view.editor()).readonly(true).bordered(false).size_full()))
    }
}
