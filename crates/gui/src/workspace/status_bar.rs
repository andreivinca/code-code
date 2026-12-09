//! The status bar: the MCP server on the left, then the branch, the last status
//! message, the build's counts and the caret position.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use code_code_core::workspace::{Content, RunState};

use super::WorkspaceView;
use crate::theme;
use crate::ui::status_bar;
use crate::ui::status_details::{Dismissed, StatusDetails};

impl WorkspaceView {
    pub(super) fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let workspace = self.model.read();
        let (bg, fg) = match workspace.run_state() {
            RunState::Idle => (theme.primary, theme.primary_foreground),
            RunState::Building | RunState::Running => (rgb(theme::BUSY).into(), rgb(0xffffff).into()),
        };
        let position = workspace.docs().active().and_then(|doc| match doc.content() {
            Content::Text { format, .. } => {
                let pos = doc.cursor();
                let eol = if format.crlf { "CRLF" } else { "LF" };
                let encoding = if format.bom { "UTF-8 with BOM" } else { "UTF-8" };
                Some(format!("Ln: {}   Ch: {}   {eol}   {encoding}", pos.line + 1, pos.character + 1))
            }
            Content::Diff { .. } => None,
        });
        let port = self.mcp_port;
        let mcp_url = code_code_mcp::local_url(port);
        let (errors, warnings) = workspace.last_build_counts();
        // The left column's own status bar: the MCP server agents connect to.
        let left = h_flex()
            .id("left-status")
            .w(self.projects_panel.read(cx).width())
            .h_full()
            .flex_none()
            .px_3()
            .gap_1()
            // The same bar as the right part, divided from it where the column ends.
            .bg(theme::left_column_overlay(theme.sidebar, bg))
            .border_r_1()
            .border_color(fg.opacity(0.25))
            .text_color(fg)
            .cursor_pointer()
            .child(Icon::new(gpui_kit::assets::IconName::Plug).xsmall())
            .child(format!("MCP {port}"))
            .on_click({
                let url = mcp_url.clone();
                move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(url.clone()))
            })
            .tooltip(move |window, cx| Tooltip::new(format!("MCP server for coding agents: {mcp_url} (click to copy)")).build(window, cx));
        let right = h_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .px_3()
            .gap_4()
            .overflow_hidden()
            .bg(bg)
            .text_color(fg)
            .when_some(workspace.branch().map(str::to_string), |this, branch| {
                // The branch / worktree picker opens above it.
                let (anchor, icon) = (&self.branch_anchor, Icon::new(gpui_kit::assets::IconName::GitBranch));
                this.child(
                    status_bar::popup_button("branch-button", icon, branch, fg, anchor, self.has_status_popup(anchor))
                        .ml(px(-8.))
                        .tooltip(|window, cx| Tooltip::new("Switch branch or worktree").build(window, cx))
                        .on_click(cx.listener(|this, _, window, cx| this.toggle_branch_picker(window, cx))),
                )
            })
            .child(
                status_bar::message_button(workspace.status(), fg, &self.status_details_anchor, self.has_status_popup(&self.status_details_anchor))
                    .tooltip(|window, cx| Tooltip::new("Click to view full status details").build(window, cx))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_status_details(window, cx))),
            )
            .when(errors + warnings > 0, |this| this.child(format!("{errors} errors, {warnings} warnings")))
            .children(position);
        h_flex().h(px(24.)).flex_none().text_xs().child(left).child(right)
    }

    fn toggle_status_details(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let anchor = self.status_details_anchor.clone();
        if self.close_status_popup(&anchor, cx) {
            self.focus_default(window, cx);
            return;
        }
        let status = SharedString::from(self.model.read().status().to_string());
        let details = cx.new(|cx| StatusDetails::new(status, cx));
        let subscription = cx.subscribe_in(&details, window, |this, _, _: &Dismissed, window, cx| {
            this.status_popup = None;
            this.focus_default(window, cx);
            cx.notify();
        });
        details.update(cx, |details, cx| details.focus(window, cx));
        self.open_status_popup(anchor, details.into(), subscription, cx);
    }
}
