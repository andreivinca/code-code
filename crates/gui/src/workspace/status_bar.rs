//! The status bar: a part under each panel of the left column (the Projects panel's holds
//! the Lead's toggle and the MCP server), then the Projects panel's toggle, the branch, the last status
//! message, the build's counts and the caret position.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use code_code_core::workspace::{Content, RunState};

use super::WorkspaceView;
use super::actions::{ToggleLead, ToggleProjects, ToggleRightPanel};
use crate::theme;
use crate::ui::status_bar;
use crate::ui::status_details::{Dismissed, StatusDetails};

/// How far a button of the bar's right part reaches into the space beside it.
const OUTSET: Pixels = px(8.);

impl WorkspaceView {
    pub(super) fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let workspace = self.model.read();
        let (bg, fg) = match workspace.run_state() {
            RunState::Idle => (theme.primary, theme.primary_foreground),
            RunState::Building | RunState::Running => (rgb(theme::BUSY).into(), rgb(theme::BRIGHT).into()),
        };
        let bg = theme::bar_color(theme.sidebar, bg);
        let position = workspace.docs().active().and_then(|doc| match doc.content() {
            Content::Text { format, .. } => {
                let pos = doc.cursor();
                let eol = if format.crlf {
                    "CRLF"
                } else {
                    "LF"
                };
                let encoding = if format.bom {
                    "UTF-8 with BOM"
                } else {
                    "UTF-8"
                };
                Some(format!("Ln: {}   Ch: {}   {eol}   {encoding}", pos.line + 1, pos.character + 1))
            }
            Content::Diff { .. } => None,
        });
        let port = self.mcp_port();
        let mcp_url = code_code_mcp::local_url(port);
        let (errors, warnings) = workspace.last_build_counts();
        // Each panel of the left column has its own part of the bar, as wide as it is. The
        // Projects panel's holds the button that shows or hides the Lead, and the
        // MCP server agents connect to.
        let widths = self.panels.widths(cx);
        let column_part = |width: Pixels| {
            h_flex()
                .w(width)
                .h_full()
                .flex_none()
                .px_1()
                .gap_2()
                // The same bar as the right part, divided from it where the panel ends.
                .bg(bg)
                .border_r_1()
                .border_color(fg.opacity(0.25))
                .text_color(fg)
        };
        let lead = widths.lead.map(column_part);
        let lead_visible = widths.lead.is_some();
        let projects = widths.projects.map(|width| {
            let lead_toggle = status_bar::icon_button("toggle-lead", panel_toggle_icon(lead_visible), fg)
                .tooltip(move |window, cx| Tooltip::new(toggle_label(lead_visible, "Lead")).action(&ToggleLead, None).build(window, cx))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_lead(cx)));
            let mcp = h_flex()
                .id("mcp-status")
                .h_full()
                .gap_1()
                .cursor_pointer()
                .child(Icon::new(gpui_kit::assets::IconName::Plug).xsmall())
                .child(format!("MCP {port}"))
                .on_click({
                    let url = mcp_url.clone();
                    move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(url.clone()))
                })
                .tooltip(move |window, cx| Tooltip::new(format!("MCP server for coding agents: {mcp_url} (click to copy)")).build(window, cx));
            column_part(width).child(lead_toggle).child(mcp)
        });
        let projects_visible = widths.projects.is_some();
        let chat = widths.chat.map(column_part);
        let projects_toggle = status_bar::icon_button("toggle-projects", panel_toggle_icon(projects_visible), fg)
            .ml(-OUTSET)
            .tooltip(move |window, cx| Tooltip::new(toggle_label(projects_visible, "Projects")).action(&ToggleProjects, None).build(window, cx))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_projects(cx)));
        let right_visible = self.right_panel_visible();
        let right_panel_toggle = status_bar::icon_button("toggle-right-panel", right_panel_toggle_icon(right_visible), fg)
            .mr(-OUTSET)
            .tooltip(move |window, cx| Tooltip::new(toggle_label(right_visible, "Right Panel")).action(&ToggleRightPanel, None).build(window, cx))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_right_panel(cx)));
        let right = h_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .px_3()
            .gap_4()
            .overflow_hidden()
            .bg(bg)
            .text_color(fg)
            .child(projects_toggle)
            .when_some(workspace.branch().map(str::to_string), |this, branch| {
                // The branch / worktree picker opens above it.
                let (anchor, icon) = (&self.branch_anchor, Icon::new(gpui_kit::assets::IconName::GitBranch));
                this.child(
                    status_bar::popup_button("branch-button", icon, branch, fg, anchor, self.has_status_popup(anchor))
                        .ml(-OUTSET)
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
            .child(div().flex_1())
            .children(position)
            .child(right_panel_toggle);
        h_flex().h(px(24.)).flex_none().text_xs().children(lead).children(projects).children(chat).child(right)
    }

    fn toggle_status_details(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let anchor = self.status_details_anchor.clone();
        if self.close_status_popup(&anchor, cx) {
            self.focus_default(window, cx);
            return;
        }
        let status = SharedString::from(self.model.read().status().to_string());
        let details = cx.new(|cx| StatusDetails::new(status, cx));
        let subscription = cx.subscribe_in(&details, window, |this, _, _: &Dismissed, window, cx| this.dismiss_status_popup(window, cx));
        details.update(cx, |details, cx| details.focus(window, cx));
        self.open_status_popup(anchor, details.into(), subscription, cx);
    }
}

/// The tooltip of a button that hides `panel` while it is `visible`, else shows it.
fn toggle_label(visible: bool, panel: &str) -> String {
    if visible {
        format!("Hide {panel}")
    } else {
        format!("Show {panel}")
    }
}

/// The icon of a button that hides a panel on the left while it is `visible`, else shows it.
fn panel_toggle_icon(visible: bool) -> Icon {
    if visible {
        Icon::new(gpui_kit::assets::IconName::PanelLeftClose)
    } else {
        Icon::new(gpui_kit::assets::IconName::PanelLeftOpen)
    }
}

/// The icon of a button that hides the right panel while it is `visible`, else shows it.
fn right_panel_toggle_icon(visible: bool) -> Icon {
    if visible {
        Icon::new(gpui_kit::assets::IconName::PanelRightClose)
    } else {
        Icon::new(gpui_kit::assets::IconName::PanelRightOpen)
    }
}
