//! The status bar: a part under the left column (a toggle for each of its panels and
//! the MCP server), then the branch, the last status message, the build's counts, what the
//! language server is doing while it loads and indexes the project, the caret
//! position and the toggles of the editor area and the right panel.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use code_code_core::workspace::{Content, RunState, ServerWork};

use super::WorkspaceView;
use super::actions::{ToggleChat, ToggleEditorArea, ToggleLead, ToggleProjects, ToggleRightPanel};
use crate::theme;
use crate::updates::{self, Click, Notice};
use crate::ui::status_bar;
use crate::ui::status_details::{Dismissed, StatusDetails};

/// How far a button of the bar's right part reaches into the space beside it.
const OUTSET: Pixels = px(8.);

/// The toggle of a panel of the left column, in the bar's left part.
struct PanelToggle {
    id: &'static str,
    icon: IconName,
    /// What the tooltip calls the panel.
    panel: &'static str,
    /// The action of the same toggle, whose key the tooltip shows.
    action: &'static dyn Action,
    /// Shows the panel, or hides it.
    toggle: fn(&mut WorkspaceView, &mut Context<WorkspaceView>),
}

impl WorkspaceView {
    pub(super) fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let workspace = self.model.read();
        let (bg, fg) = match workspace.run_state() {
            RunState::Idle => (theme.primary, theme.primary_foreground),
            RunState::Building | RunState::Running => (rgb(theme::BUSY).into(), rgb(theme::BRIGHT).into()),
        };
        let bg = theme::bar_color(theme.sidebar, bg);
        let editor_visible = self.editor_area_visible();
        let position = workspace.docs().active().filter(|_| editor_visible).and_then(|doc| match doc.content() {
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
            Content::Diff { .. } | Content::View(_) | Content::Image => None,
        });
        let port = self.mcp_port();
        let mcp_url = code_code_mcp::local_url(port);
        let (errors, warnings) = workspace.last_build_counts();
        // The left column has one part of the bar, as wide as it is (as wide as what it
        // holds while the column is hidden): a toggle for each of its panels, and the MCP
        // server agents connect to.
        let widths = self.panels.widths(cx);
        let column_width = self.column_width(widths);
        let toggles = [
            (PanelToggle { id: "toggle-lead", icon: IconName::Crown, panel: "Lead", action: &ToggleLead, toggle: Self::toggle_lead }, widths.lead.is_some()),
            (PanelToggle { id: "toggle-projects", icon: IconName::FolderTree, panel: "Projects", action: &ToggleProjects, toggle: Self::toggle_projects }, widths.projects.is_some()),
            (PanelToggle { id: "toggle-chat", icon: IconName::MessagesSquare, panel: "Chat", action: &ToggleChat, toggle: Self::toggle_chat }, widths.chat.is_some()),
        ]
        .map(|(PanelToggle { id, icon, panel, action, toggle }, visible)| {
            status_bar::toggle_button(id, Icon::new(icon), visible, fg)
                .tooltip(move |window, cx| Tooltip::new(toggle_label(visible, panel)).action(action, None).build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| toggle(this, cx)))
        });
        let mcp = h_flex()
            .id("mcp-status")
            .h_full()
            .gap_1()
            .cursor_pointer()
            .child(Icon::new(IconName::Plug).xsmall())
            .child(format!("MCP {port}"))
            .on_click({
                let url = mcp_url.clone();
                move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(url.clone()))
            })
            .tooltip(move |window, cx| Tooltip::new(format!("MCP server for coding agents: {mcp_url} (click to copy)")).build(window, cx));
        let column = h_flex()
            .map(|el| match column_width {
                Some(width) => width.apply(el),
                None => el.flex_none().pr_3(),
            })
            .h_full()
            .px_1()
            .gap_0p5()
            .items_center()
            // The same bar as the right part, divided from it where the column ends.
            .bg(bg)
            .text_color(fg)
            .children(toggles)
            .child(div().w_2())
            .child(mcp);
        let right_visible = self.right_panel_visible();
        let ide_toggles = h_flex()
            .flex_none()
            .h_full()
            .gap_0p5()
            .items_center()
            .mr(-OUTSET)
            .child(
                status_bar::toggle_button("toggle-editor-area", Icon::new(IconName::SquareCode), editor_visible, fg)
                    .tooltip(move |window, cx| Tooltip::new(toggle_label(editor_visible, "Editor Area")).action(&ToggleEditorArea, None).build(window, cx))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_editor_area(cx))),
            )
            .child(
                status_bar::toggle_button("toggle-right-panel", Icon::new(IconName::Files), right_visible, fg)
                    .tooltip(move |window, cx| Tooltip::new(toggle_label(right_visible, "Right Panel")).action(&ToggleRightPanel, None).build(window, cx))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_right_panel(cx))),
            );
        // Everything before the toggles gives way to them when the bar is narrow.
        let details = h_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .gap_4()
            .overflow_hidden()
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
            .when_some(workspace.server_work(), |this, work| {
                let label = div().min_w_0().max_w(px(420.)).truncate().child(server_work_label(&work));
                this.child(h_flex().min_w_0().gap_1().child(Icon::new(IconName::LoaderCircle).xsmall().flex_none()).child(label))
            })
            .children(updates::notice(cx).map(|notice| update_button(notice, fg)))
            .children(position);
        let right = self
            .size_beside_column(column_width, h_flex())
            .h_full()
            .px_3()
            .gap_4()
            .overflow_hidden()
            .bg(bg)
            // On the pixel where the column's splitter draws its line above.
            .border_l_1()
            .border_color(fg.opacity(0.25))
            .text_color(fg)
            .child(details)
            .child(ide_toggles);
        h_flex().h(px(24.)).flex_none().text_xs().child(column).child(right)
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

/// The status bar's notice about updates: a newer release downloads its installer, or
/// opens its page where there is none; a downloaded one restarts code-code into it; any
/// other answer hides.
fn update_button(notice: Notice, fg: Hsla) -> Stateful<Div> {
    let Notice { label, tooltip, click } = notice;
    status_bar::button("update-notice", Icon::new(gpui_kit::assets::IconName::CircleArrowUp), label, fg)
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .on_click(move |_, _, cx| match &click {
            Click::OpenPage(url) => cx.open_url(url),
            Click::Download => updates::download(cx),
            Click::Restart => updates::request_restart(cx),
            Click::Dismiss => updates::dismiss(cx),
            Click::Nothing => {}
        })
}

/// What the bar says of the language server's work: `Rust: Indexing 45% · 12/30 (serde)`.
fn server_work_label(ServerWork { language, work }: &ServerWork) -> String {
    let mut label = format!("{language}: {}", work.title);
    if let Some(percentage) = work.percentage {
        label.push_str(&format!(" {percentage}%"));
    }
    if let Some(message) = &work.message {
        label.push_str(&format!(" · {message}"));
    }
    label
}

/// The tooltip of a button that hides `panel` while it is `visible`, else shows it.
fn toggle_label(visible: bool, panel: &str) -> String {
    if visible {
        format!("Hide {panel}")
    } else {
        format!("Show {panel}")
    }
}
