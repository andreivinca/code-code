//! The bar over a document the project's plugin runs (a query): Execute, which runs the
//! selection when there is one and else the whole text, Cancel while it runs, and the
//! context it runs in (the database), picked from those the plugin offers. Also the run
//! toolbar's Run and Stop for such a project.

use code_code_core::events::DocumentId;
use code_code_core::workspace::{Command, Reply};
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::WorkspaceView;
use super::actions::ExecuteQuery;
use crate::theme;
use crate::ui::buttons;

/// The key context of a query's editor, where F5 runs the query rather than the project.
pub(super) const KEY_CONTEXT: &str = "QueryEditor";

impl WorkspaceView {
    /// Whether document `id` is one the project's plugin runs.
    pub(super) fn runs_document(&self, id: DocumentId) -> bool {
        let workspace = self.model.read();
        workspace.text_runner().is_some() && workspace.document(id).is_some_and(|doc| doc.is_scratch())
    }

    /// The bar over query `id`.
    pub(super) fn render_query_bar(&self, id: DocumentId, cx: &mut Context<Self>) -> Option<Div> {
        let workspace = self.model.read();
        let runner = workspace.text_runner()?;
        let doc = workspace.document(id)?;
        let context = doc.context().map(str::to_string);
        let running = workspace.running().map(|running| running.what.clone());
        drop(workspace);
        let contexts = self.contexts.clone().unwrap_or_default();
        let weak = cx.weak_entity();
        let label = format!("{}: {}", runner.context_label, context.as_deref().unwrap_or("default"));
        let theme = cx.theme();
        Some(
            h_flex()
                .flex_none()
                .h(px(32.))
                .px_1()
                .gap_1()
                .border_b_1()
                .border_color(theme.border)
                .child(
                    buttons::ghost_button(Button::new("query-execute"))
                        .icon(IconName::Play)
                        .label("Execute")
                        .disabled(running.is_some())
                        .tooltip("Execute the selection, or all of it (F5, Ctrl+Enter)")
                        .on_click(cx.listener(move |this, _, window, cx| this.execute_query(id, window, cx))),
                )
                .child(
                    buttons::icon_button("query-cancel", IconName::CircleStop, "Cancel the Query")
                        .disabled(running.is_none())
                        .on_click(cx.listener(|this, _, window, cx| this.send(Command::CancelRun, window, cx))),
                )
                .child(
                    buttons::ghost_button(Button::new("query-context")).label(label).dropdown_menu(move |menu, _, _| {
                        contexts.iter().fold(menu, |menu, context| {
                            let (weak, context) = (weak.clone(), context.clone());
                            menu.item(PopupMenuItem::new(context.clone()).on_click(move |_, window, cx| {
                                let context = Some(context.clone());
                                let _ = weak.update(cx, |this, cx| this.send(Command::SetDocumentContext { id, context }, window, cx));
                            }))
                        })
                    }),
                )
                .when_some(running, |el, running| el.child(div().text_xs().text_color(theme.muted_foreground).child(format!("Running {running}...")))),
        )
    }

    /// The run toolbar's buttons of a project whose plugin runs documents: Run, which executes
    /// the active query (its selection, or all of it), and Stop while one runs. None for
    /// other projects.
    pub(super) fn render_query_run_buttons(&self, cx: &mut Context<Self>) -> Option<Div> {
        let workspace = self.model.read();
        workspace.text_runner()?;
        let running = workspace.running().is_some();
        let active = workspace.docs().active().map(|doc| doc.id());
        drop(workspace);
        let query = active.filter(|id| self.runs_document(*id));
        let button = match (running, query) {
            (true, _) => buttons::icon_button("stop-query", Icon::new(IconName::Square).text_color(rgb(theme::ERROR)), "Cancel the Query")
                .on_click(cx.listener(|this, _, window, cx| this.send(Command::CancelRun, window, cx))),
            (false, Some(id)) => buttons::icon_button("run-query", Icon::new(IconName::Play).text_color(rgb(theme::RUNNING)), "Execute the Selection, or All of the Query (F5)")
                .on_click(cx.listener(move |this, _, window, cx| this.execute_query(id, window, cx))),
            (false, None) => buttons::icon_button("run-query", Icon::new(IconName::Play), "Execute (open a query first)").disabled(true),
        };
        Some(h_flex().gap_0p5().child(button))
    }

    /// Run query `id`: its selection when there is one, else all of it.
    pub(super) fn execute_query(&mut self, id: DocumentId, window: &mut Window, cx: &mut Context<Self>) {
        let selection = self.editors.editor(id).map(|editor| editor.read(cx).selected_text().to_string()).filter(|text| !text.trim().is_empty());
        self.send(Command::RunDocument { id, only: selection }, window, cx);
    }

    pub(super) fn on_execute_query(&mut self, _: &ExecuteQuery, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.model.read().docs().active().map(|doc| doc.id());
        if let Some(id) = active {
            self.execute_query(id, window, cx);
        }
    }

    /// Ask the plugin once for the contexts its documents run in (the server's databases).
    pub(super) fn sync_contexts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.contexts.is_some() || self.model.read().text_runner().is_none() {
            return;
        }
        self.contexts = Some(Vec::new());
        let pending = self.model.send(Command::Contexts);
        self.answer_then(pending, window, cx, |this, reply, _, cx| {
            if let Reply::Words(contexts) = reply {
                this.contexts = Some(contexts);
                cx.notify();
            }
        });
    }
}
