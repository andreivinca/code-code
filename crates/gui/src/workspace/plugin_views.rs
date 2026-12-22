//! The views the project's plugin shows ([`PluginView`]): one for each document that is
//! one, and for each result under a query that ran.

use std::collections::HashMap;

use code_code_core::workspace::{Command, Reply, ViewTarget};
use gpui_kit::*;

use super::WorkspaceView;
use crate::panels::plugin_view::{PluginView, PluginViewEvent};

/// The views open, by where the workspace shows them, each with the subscription that
/// hears what it asks.
#[derive(Default)]
pub(super) struct PluginViews(HashMap<ViewTarget, (Entity<PluginView>, Subscription)>);

impl PluginViews {
    /// The view at `target`, while it is open.
    pub(super) fn at(&self, target: ViewTarget) -> Option<Entity<PluginView>> {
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
            let view = cx.new(|cx| PluginView::new(self.model.downgrade(), target, cx));
            let events = cx.subscribe_in(&view, window, move |this, _, event: &PluginViewEvent, window, cx| this.on_plugin_view_event(target, event, window, cx));
            self.plugin_views.0.insert(target, (view, events));
        }
    }

    /// Do what the view at `target` asks.
    fn on_plugin_view_event(&mut self, target: ViewTarget, event: &PluginViewEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            PluginViewEvent::Edit(edit) => self.send(Command::EditGrid { target, edit: edit.clone() }, window, cx),
            PluginViewEvent::Apply => self.send(Command::ApplyChanges { target }, window, cx),
            PluginViewEvent::Refresh => self.send(Command::RefreshView { target }, window, cx),
            PluginViewEvent::Preview => self.send_then(Command::DescribeChanges { target }, window, cx, |this, reply, window, cx| {
                if let Reply::Text(Some(text)) = reply {
                    this.send(Command::NewText { text, context: None, run: false }, window, cx);
                }
            }),
            PluginViewEvent::Failed(error) => self.report(error),
        }
    }
}
