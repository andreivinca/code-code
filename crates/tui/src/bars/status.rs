//! The status bar: a toggle for each panel of the left column and the MCP server's port,
//! then what the project shown does and where the caret is, and the toggles of the editor
//! area and the right panel.

use code_code_core::plugin::remote::Connection;
use code_code_core::state::WindowState;
use code_code_core::workspace::{Content, Document, RunState, ServerWork, WorkspaceState};
use code_code_tui_kit::theme;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};

use crate::app::Action;
use crate::layout::{Layout, Panel};
use crate::ui::{Painter, text};

pub struct StatusBar<'a> {
    pub layout: &'a Layout,
    pub window: &'a WindowState,
    pub connection: Connection,
    pub state: &'a dyn WorkspaceState,
    pub mcp_port: u16,
    /// The caret of the document shown: its line and column, from 1.
    pub caret: Option<(usize, usize)>,
}

/// What shows or hides a panel, by an icon like the desktop's.
struct PanelToggle {
    icon: &'static str,
    panel: Panel,
    /// What the hint calls the panel.
    name: &'static str,
}

/// The toggles of the left column's panels, from the left.
const COLUMN: [PanelToggle; 3] = [
    PanelToggle { icon: " ♛ ", panel: Panel::Lead, name: "Lead" },
    PanelToggle { icon: " ▤ ", panel: Panel::Projects, name: "Projects" },
    PanelToggle { icon: " ❝ ", panel: Panel::Chat, name: "Chat" },
];

/// The toggles of the panels beside the column, from the right.
const AREAS: [PanelToggle; 2] = [
    PanelToggle { icon: " ❐ ", panel: Panel::Right, name: "Right Panel" },
    PanelToggle { icon: " </> ", panel: Panel::Editor, name: "Editor Area" },
];

pub fn draw(painter: &mut Painter, bar: &StatusBar) {
    let area = bar.layout.status;
    let color = color(bar);
    painter.fill(area, color);
    let mut left = area.x;
    let mut hint = None;
    for toggle in &COLUMN {
        let button = Rect { x: left, width: toggle.width(), ..area };
        hint = hint.or(toggle.draw(painter, button, bar));
        left += button.width + 1;
    }
    let port = format!(" MCP {} ", bar.mcp_port);
    left += painter.button(left, area.y, &port, theme::BRIGHT, Action::Copy(code_code_mcp::local_url(bar.mcp_port)));
    let mut right = area.right();
    for toggle in &AREAS {
        let x = right.saturating_sub(toggle.width());
        if x <= left {
            break;
        }
        hint = hint.or(toggle.draw(painter, Rect { x, width: toggle.width(), ..area }, bar));
        right = x.saturating_sub(1);
    }
    let details = Rect { x: left + 1, width: right.saturating_sub(left + 2), ..area };
    match hint {
        Some(hint) => {
            painter.text(details.x, details.y, details.width, &hint, theme::BRIGHT);
        }
        None => draw_details(painter, details, bar),
    }
}

/// The bar's color, which says whether the project runs, or is on a machine not reached.
fn color(bar: &StatusBar) -> Color {
    if matches!(bar.connection, Connection::Connecting | Connection::Offline(_)) {
        return theme::AWAY;
    }
    match bar.state.run_state() {
        RunState::Idle => theme::STATUS,
        RunState::Building | RunState::Running => theme::BUSY,
    }
}

impl PanelToggle {
    fn width(&self) -> u16 {
        text::width(self.icon) as u16
    }

    /// Draw the icon in `area`, lit while its panel shows; what a click does, while the
    /// pointer is on it.
    fn draw(&self, painter: &mut Painter, area: Rect, bar: &StatusBar) -> Option<String> {
        let visible = self.panel.is_visible(bar.window);
        let color = color(bar);
        let style = match visible {
            true => Style::new().fg(theme::BRIGHT).bg(theme::lit(color)),
            false => Style::new().fg(theme::dimmed(color)),
        };
        painter.button(area.x, area.y, self.icon, style, Action::Toggle(self.panel));
        let keys = format!("Alt+{}", self.panel.letter().to_ascii_uppercase());
        painter.is_hovered(area).then(|| match visible {
            true => format!("Hide {} ({keys} goes to it, then hides it)", self.name),
            false => format!("Show {} ({keys})", self.name),
        })
    }
}

/// Draw the last status message, the build's counts and the language server's work, and
/// the caret's place at the end.
fn draw_details(painter: &mut Painter, area: Rect, bar: &StatusBar) {
    let state = bar.state;
    let mut right = area.right();
    if let Some(place) = state.docs().active().and_then(|document| place_label(document, bar.caret))
        && text::width(&place) + 10 < usize::from(area.width)
    {
        right = painter.text_before(right, area.y, &place, theme::BRIGHT).saturating_sub(2);
    }
    let mut parts = Vec::new();
    parts.push(match &bar.connection {
        Connection::Connecting => "Connecting…".to_string(),
        Connection::Offline(_) => "Offline".to_string(),
        Connection::Idle | Connection::Online => state.status().lines().next().unwrap_or_default().to_string(),
    });
    let (errors, warnings) = state.last_build_counts();
    if errors + warnings > 0 {
        parts.push(format!("{errors} errors, {warnings} warnings"));
    }
    parts.extend(state.server_work().map(|work| work_label(&work)));
    parts.retain(|part| !part.is_empty());
    painter.text(area.x, area.y, right.saturating_sub(area.x), &parts.join("   "), theme::BRIGHT);
}

/// Where `caret` of `document` is, and how its file ends its lines and is encoded.
fn place_label(document: &Document, caret: Option<(usize, usize)>) -> Option<String> {
    let Content::Text { format, .. } = document.content() else {
        return None;
    };
    let (line, column) = caret?;
    let ends = match format.crlf {
        true => "CRLF",
        false => "LF",
    };
    let encoding = match format.bom {
        true => "UTF-8 with BOM",
        false => "UTF-8",
    };
    Some(format!("Ln {line}, Ch {column}  {ends}  {encoding}"))
}

/// What the bar says of the language server's work: `Rust: Indexing 45% · 12/30 (serde)`.
fn work_label(ServerWork { language, work }: &ServerWork) -> String {
    let mut label = format!("{language}: {}", work.title);
    if let Some(percentage) = work.percentage {
        label.push_str(&format!(" {percentage}%"));
    }
    if let Some(message) = &work.message {
        label.push_str(&format!(" · {message}"));
    }
    label
}
