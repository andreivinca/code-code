//! The status bar: a part under the left column (a toggle for each of its panels and
//! the MCP server), then the last status message, the build's counts, what the
//! language server is doing while it loads and indexes the project, the caret
//! position and the toggles of the editor area and the right panel.

use gpui_kit::component::input::Position;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use code_code_core::plugin::remote::Connection;
use code_code_core::workspace::{Content, Document, RunState, ServerWork};

use super::WorkspaceView;
use super::actions::{ToggleChat, ToggleEditorArea, ToggleLead, ToggleProjects, ToggleRightPanel};
use super::layout::Column;
use crate::shell::ColumnPanel;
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
    panel: ColumnPanel,
    /// What the tooltip calls the panel.
    name: &'static str,
    /// The action of the same toggle, whose key the tooltip shows.
    action: &'static dyn Action,
    /// Shows the panel, or hides it.
    toggle: fn(&mut WorkspaceView, &mut Context<WorkspaceView>),
}

impl WorkspaceView {
    /// The status bar: a part under the left column, and one right of it. Its color says
    /// whether the project runs, or is on a machine that is not reached. While a notice
    /// stands in place of the editors, only the window's parts show: nothing of the
    /// workspace behind it.
    pub(super) fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let run_state = match self.notice {
            Some(_) => RunState::Idle,
            None => self.model.read().run_state(),
        };
        let is_away = matches!(self.model.connection(), Connection::Connecting | Connection::Offline(_));
        let (bg, fg) = match run_state {
            _ if is_away => (rgb(theme::AWAY).into(), rgb(theme::BRIGHT).into()),
            RunState::Idle => (theme.primary, theme.primary_foreground),
            RunState::Building | RunState::Running => (rgb(theme::BUSY).into(), rgb(theme::BRIGHT).into()),
        };
        let bg = theme::bar_color(theme.sidebar, bg);
        let column = self.panels.column(cx);
        let column_width = self.column_width(&column);
        let left = h_flex()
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
            .children(self.render_column_toggles(&column, fg, cx))
            .child(div().w_2())
            .child(self.render_mcp_status());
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
            .map(|el| match self.notice {
                Some(_) => el.child(details_row().child(div().flex_1()).children(update_notice(fg, cx))),
                None => el.child(self.render_workspace_status(fg, cx)).child(self.render_area_toggles(fg, cx)),
            });
        h_flex().h(px(24.)).flex_none().text_xs().child(left).child(right)
    }

    /// A toggle for each panel of the left `column`.
    fn render_column_toggles(&self, column: &Column, fg: Hsla, cx: &mut Context<Self>) -> [impl IntoElement; 3] {
        [
            PanelToggle { id: "toggle-lead", icon: IconName::Crown, panel: ColumnPanel::Lead, name: "Lead", action: &ToggleLead, toggle: Self::toggle_lead },
            PanelToggle { id: "toggle-projects", icon: IconName::FolderTree, panel: ColumnPanel::Projects, name: "Projects", action: &ToggleProjects, toggle: Self::toggle_projects },
            PanelToggle { id: "toggle-chat", icon: IconName::MessagesSquare, panel: ColumnPanel::Chat, name: "Chat", action: &ToggleChat, toggle: Self::toggle_chat },
        ]
        .map(|PanelToggle { id, icon, panel, name, action, toggle }| {
            let visible = column.shows(panel);
            status_bar::toggle_button(id, Icon::new(icon), visible, fg)
                .tooltip(move |window, cx| Tooltip::new(toggle_label(visible, name)).action(action, None).build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| toggle(this, cx)))
                .test_support()
        })
    }

    /// The MCP server agents connect to; clicking copies its address.
    fn render_mcp_status(&self) -> impl IntoElement {
        let port = self.mcp_port();
        let url = code_code_mcp::local_url(port);
        h_flex()
            .id("mcp-status")
            .h_full()
            .gap_1()
            .cursor_pointer()
            .child(Icon::new(IconName::Plug).xsmall())
            .child(format!("MCP {port}"))
            .on_click({
                let url = url.clone();
                move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(url.clone()))
            })
            .tooltip(move |window, cx| Tooltip::new(format!("MCP server for coding agents: {url} (click to copy)")).build(window, cx))
    }

    /// What the bar says of the workspace: its last status message, the build's counts,
    /// the language server's work and the caret's position.
    fn render_workspace_status(&self, fg: Hsla, cx: &mut Context<Self>) -> Div {
        let workspace = self.model.read();
        let (errors, warnings) = workspace.last_build_counts();
        let message = status_bar::message_button(workspace.status(), fg, &self.status_details_anchor, self.has_status_popup(&self.status_details_anchor))
            .tooltip(|window, cx| Tooltip::new("Click to view full status details").build(window, cx))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_status_details(window, cx)));
        let server_work = workspace.server_work().map(|work| {
            let label = div().min_w_0().max_w(px(420.)).truncate().child(server_work_label(&work));
            h_flex().min_w_0().gap_1().child(Icon::new(IconName::LoaderCircle).xsmall().flex_none()).child(label)
        });
        let document_shown = self.editor_area_visible() && self.shown_agent.is_none();
        let position = workspace.docs().active().filter(|_| document_shown).and_then(|doc| position_label(doc, self.caret(doc, cx)));
        details_row()
            .child(message)
            .when(errors + warnings > 0, |this| this.child(format!("{errors} errors, {warnings} warnings")))
            .child(div().flex_1())
            .children(server_work)
            .children(update_notice(fg, cx))
            .children(position)
    }

    /// Where the caret of `doc` is in this window: the workspace of another machine does not
    /// say each time it moves.
    fn caret(&self, doc: &Document, cx: &App) -> Position {
        self.editors.editor(doc.id()).map_or(doc.cursor(), |editor| editor.read(cx).cursor_position())
    }

    /// The toggles of the editor area and the right panel, at the bar's end.
    fn render_area_toggles(&self, fg: Hsla, cx: &mut Context<Self>) -> Div {
        let (editor_visible, right_visible) = (self.editor_area_visible(), self.right_panel_visible());
        h_flex()
            .flex_none()
            .h_full()
            .gap_0p5()
            .items_center()
            .mr(-OUTSET)
            .child(
                status_bar::toggle_button("toggle-editor-area", Icon::new(IconName::SquareCode), editor_visible, fg)
                    .tooltip(move |window, cx| Tooltip::new(toggle_label(editor_visible, "Editor Area")).action(&ToggleEditorArea, None).build(window, cx))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_editor_area(cx)))
                    .test_support(),
            )
            .child(
                status_bar::toggle_button("toggle-right-panel", Icon::new(IconName::Files), right_visible, fg)
                    .tooltip(move |window, cx| Tooltip::new(toggle_label(right_visible, "Right Panel")).action(&ToggleRightPanel, None).build(window, cx))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_right_panel(cx)))
                    .test_support(),
            )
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

/// The bar's row of details, which gives way to the toggles after it when the bar is narrow.
fn details_row() -> Div {
    h_flex().flex_1().min_w_0().h_full().gap_4().overflow_hidden()
}

/// Where the `caret` of `doc` is, and how its file ends its lines and is encoded; `None`
/// for a tab without text.
fn position_label(doc: &Document, caret: Position) -> Option<String> {
    let Content::Text { format, .. } = doc.content() else {
        return None;
    };
    let (line, character) = (caret.line + 1, caret.character + 1);
    let eol = match format.crlf {
        true => "CRLF",
        false => "LF",
    };
    let encoding = match format.bom {
        true => "UTF-8 with BOM",
        false => "UTF-8",
    };
    Some(format!("Ln: {line}   Ch: {character}   {eol}   {encoding}"))
}

/// The button about updates, while there is something to say of them.
fn update_notice(fg: Hsla, cx: &App) -> Option<Stateful<Div>> {
    updates::notice(cx).map(|notice| update_button(notice, fg))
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
