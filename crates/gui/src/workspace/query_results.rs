//! The results of a query that ran, under its text in its own tab ([`ResultsPanel`]).

use std::rc::Rc;

use code_code_core::events::DocumentId;
use code_code_core::workspace::{Command, ViewTarget};
use code_code_view_ui::{Pointer, ResultTab, ResultsPanel};
use gpui_kit::*;

use super::WorkspaceView;

impl WorkspaceView {
    /// The results of document `id`'s run: their tabs over the one shown; `None` before it
    /// runs and once they are closed.
    pub(super) fn render_query_results(&self, id: DocumentId, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (tabs, active, shown) = {
            let workspace = self.model.read();
            let results = workspace.document(id)?.results();
            let shown = results.active()?.id;
            (results.iter().map(|result| ResultTab::of(&result.view)).collect(), results.active_index(), shown)
        };
        let shown = self.plugin_views.at(ViewTarget::Result(shown)).map(IntoElement::into_any_element);
        let (selecting, closing) = (cx.weak_entity(), cx.weak_entity());
        let on_select = Rc::new(move |ix: usize, window: &mut Window, cx: &mut App| {
            let _ = selecting.update(cx, |this, cx| this.send(Command::SelectResult { id, ix }, window, cx));
        });
        let on_close = Rc::new(move |window: &mut Window, cx: &mut App| {
            let _ = closing.update(cx, |this, cx| this.send(Command::CloseResults { id }, window, cx));
        });
        Some(ResultsPanel { tabs, active, pointer: Pointer::Mouse, shown, on_select, on_close }.into_any_element())
    }
}
