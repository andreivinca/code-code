//! The views the project's plugin shows ([`PluginView`]): one for each document that is
//! one, and for each result under a query that ran.

use std::collections::HashMap;

use code_code_core::handle::WeakWorkspaceHandle;
use code_code_core::plugin::export::ExportFormat;
use code_code_core::plugin::view::View;
use code_code_core::workspace::{Command, Reply, ViewTarget};
use code_code_view_ui::{PluginView, PluginViewEvent, Pointer, ViewSource, exported};
use gpui_kit::*;

use super::WorkspaceView;
use crate::ui::prompts;

/// A view as its workspace has it now.
pub(super) struct WorkspaceSource {
    workspace: WeakWorkspaceHandle,
    /// Where the workspace shows it.
    target: ViewTarget,
}

impl ViewSource for WorkspaceSource {
    fn read<R>(&self, read: impl FnOnce(&View) -> R) -> Option<R> {
        let workspace = self.workspace.upgrade()?;
        let workspace = workspace.read();
        workspace.view_at(self.target).map(read)
    }

    fn id(&self) -> String {
        match self.target {
            ViewTarget::Document(id) => format!("doc-{id:?}"),
            ViewTarget::Result(id) => format!("result-{id}"),
        }
    }

    fn refreshes(&self) -> bool {
        matches!(self.target, ViewTarget::Document(_))
    }
}

/// The views open, by where the workspace shows them, each with the subscription that
/// hears what it asks.
#[derive(Default)]
pub(super) struct PluginViews(HashMap<ViewTarget, (Entity<PluginView<WorkspaceSource>>, Subscription)>);

impl PluginViews {
    /// The view at `target`, while it is open.
    pub(super) fn at(&self, target: ViewTarget) -> Option<Entity<PluginView<WorkspaceSource>>> {
        self.0.get(&target).map(|(view, _)| view.clone())
    }
}

impl WorkspaceView {
    /// One for each view the workspace shows now; those of closed ones go.
    pub(super) fn sync_plugin_views(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let targets: Vec<ViewTarget> = {
            let workspace = self.model.read();
            let documents = workspace.docs().iter().filter(|doc| doc.view().is_some()).map(|doc| ViewTarget::Document(doc.id()));
            let results = workspace.docs().iter().flat_map(|doc| doc.results().iter()).map(|result| ViewTarget::Result(result.id));
            documents.chain(results).collect()
        };
        self.plugin_views.0.retain(|target, _| targets.contains(target));
        for target in targets {
            if self.plugin_views.0.contains_key(&target) {
                continue;
            }
            let view = cx.new(|cx| PluginView::new(WorkspaceSource { workspace: self.model.downgrade(), target }, Pointer::Mouse, cx));
            let events = cx.subscribe_in(&view, window, move |this, _, event: &PluginViewEvent, window, cx| this.on_plugin_view_event(target, event, window, cx));
            self.plugin_views.0.insert(target, (view, events));
        }
    }

    /// Do what the view at `target` asks.
    fn on_plugin_view_event(&mut self, target: ViewTarget, event: &PluginViewEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            PluginViewEvent::Edit(edits) => self.send(Command::EditGrid { target, edits: edits.clone() }, window, cx),
            PluginViewEvent::Apply => self.send(Command::ApplyChanges { target }, window, cx),
            PluginViewEvent::Refresh => self.send(Command::RefreshView { target }, window, cx),
            PluginViewEvent::Preview => self.send_then(Command::DescribeChanges { target }, window, cx, |this, reply, window, cx| {
                if let Reply::Text(Some(text)) = reply {
                    this.send(Command::NewText { text, context: None, run: false }, window, cx);
                }
            }),
            PluginViewEvent::Export(format) => self.export_view(target, *format, window, cx),
            PluginViewEvent::Refused(error) => self.report(error),
        }
    }

    /// Write the grid of the view at `target` in `format` to a file the user picks.
    fn export_view(&mut self, target: ViewTarget, format: ExportFormat, window: &mut Window, cx: &mut Context<Self>) {
        let file = {
            let workspace = self.model.read();
            let runs = workspace.text_runner().map(|runner| runner.extension);
            workspace.view_at(target).and_then(|view| exported(view, format, runs.as_deref()))
        };
        let Some((text, name)) = file else {
            return;
        };
        let directory = dirs::download_dir().or_else(dirs::home_dir).unwrap_or_default();
        let picked = prompts::pick_new_path(&directory, &name, cx);
        cx.spawn_in(window, async move |this, cx| {
            let Some(path) = picked.await else {
                return;
            };
            if let Err(error) = std::fs::write(&path, text) {
                let error = anyhow::anyhow!("Could not write {}: {error}", path.display());
                let _ = this.update(cx, |this, _| this.report(&error));
            }
        })
        .detach();
    }
}
