//! The bar over a document the project's plugin runs (a query): the context it runs in
//! (the database), picked from those the plugin offers, and what runs. The run toolbar's
//! Run executes the query (the selection when there is one, else the whole text), and
//! its Stop cancels it.

use code_code_core::events::DocumentId;
use code_code_core::workspace::{Command, Reply};
use code_code_touch_kit::RoomyDropdownMenu as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::WorkspaceView;
use super::actions::ExecuteQuery;
use crate::theme;
use crate::ui::{buttons, panel_header};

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
        let weak = cx.weak_entity();
        let label = format!("{}: {}", runner.context_label, context.as_deref().unwrap_or("default"));
        let muted = cx.theme().muted_foreground;
        // As high as the headers of the panels beside it, in line with them.
        Some(
            panel_header::header(cx)
                .px_1()
                .gap_1()
                .child(
                    buttons::ghost_button(Button::new("query-context"), cx)
                        .label(label)
                        .roomy_dropdown_menu(move |menu, window, cx| context_menu(menu, &weak, id, window, cx)),
                )
                .when_some(running, |el, running| el.child(div().text_xs().text_color(muted).child(format!("Running {running}...")))),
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
            (true, _) => buttons::icon_button("stop-query", Icon::new(IconName::Square).text_color(rgb(theme::ERROR)), "Cancel the Query", cx)
                .on_click(cx.listener(|this, _, window, cx| this.send(Command::CancelRun, window, cx))),
            (false, Some(id)) => buttons::icon_button("run-query", Icon::new(IconName::Play).text_color(rgb(theme::RUNNING)), "Execute the Selection, or All of the Query (F5)", cx)
                .on_click(cx.listener(move |this, _, window, cx| this.execute_query(id, window, cx))),
            (false, None) => buttons::icon_button("run-query", Icon::new(IconName::Play), "Execute (open a query first)", cx).disabled(true),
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
}

/// The contexts query `id` of `view` can run in (the server's databases). The plugin is
/// asked for them each time the menu opens, which fills once the answer comes, or says
/// why there is none.
fn context_menu(menu: PopupMenu, view: &WeakEntity<WorkspaceView>, id: DocumentId, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let Ok(asked) = view.read_with(cx, |this, _| this.model.send(Command::Contexts)) else {
        return menu;
    };
    let view = view.clone();
    cx.spawn_in(window, async move |menu, cx| {
        let answer = asked.await;
        let _ = menu.update_in(cx, |menu, window, cx| {
            menu.rebuild(window, cx, |menu, _, _| match answer {
                Ok(Reply::Words(contexts)) => contexts.into_iter().fold(menu, |menu, context| menu.item(context_item(context, view.clone(), id))),
                Ok(_) => menu,
                Err(error) => menu.label(format!("{error:#}")),
            });
        });
    })
    .detach();
    menu.label("Loading...")
}

/// The menu entry that has query `id` of `view` run in `context`.
fn context_item(context: String, view: WeakEntity<WorkspaceView>, id: DocumentId) -> PopupMenuItem {
    PopupMenuItem::new(context.clone()).on_click(move |_, window, cx| {
        let context = Some(context.clone());
        let _ = view.update(cx, |this, cx| this.send(Command::SetDocumentContext { id, context }, window, cx));
    })
}
