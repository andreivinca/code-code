//! How the window is laid out for one workspace: the left column with the panels every
//! workspace shares, the editor area over the bottom panel, and the right panel.

use gpui_kit::component::resizable::ResizableState;
use gpui_kit::component::{h_flex, resizable_panel, v_resizable};
use gpui_kit::*;

use code_code_core::state::AppState;

use super::{WorkspaceView, side_panel};
use crate::shell::{ChatPanel, ColumnPanel, LeadPanel, ProjectThreads, ProjectsPanel};

/// The panels of the left column, which every workspace view shows: the Lead, the
/// Projects panel, then the Chat panel. Each can be hidden; the title bar shows the
/// threads of the projects' chats even then.
#[derive(Clone)]
pub struct Panels {
    pub projects: Entity<ProjectsPanel>,
    pub lead: Entity<LeadPanel>,
    pub chat: Entity<ChatPanel>,
    pub threads: Entity<ProjectThreads>,
}

/// The panels of the left column that show, in their order, with their widths.
pub(super) struct Column(Vec<(ColumnPanel, Pixels)>);

impl Panels {
    /// The visible ones.
    pub(super) fn column(&self, cx: &App) -> Column {
        let (lead, projects, chat) = (self.lead.read(cx), self.projects.read(cx), self.chat.read(cx));
        let panels = [
            (ColumnPanel::Lead, lead.is_visible(), lead.width()),
            (ColumnPanel::Projects, projects.is_visible(), projects.width()),
            (ColumnPanel::Chat, chat.is_visible(), chat.width()),
        ];
        Column(panels.into_iter().filter(|(_, visible, _)| *visible).map(|(panel, _, width)| (panel, width)).collect())
    }
}

impl Column {
    /// Whether `panel` shows.
    pub(super) fn shows(&self, panel: ColumnPanel) -> bool {
        self.0.iter().any(|(shown, _)| *shown == panel)
    }

    /// The width of the whole column; `None` while every panel of it is hidden.
    fn width(&self) -> Option<Pixels> {
        self.0.iter().map(|(_, width)| *width).reduce(|total, width| total + width)
    }
}

/// How wide the left column, or one of its panels, is laid out.
#[derive(Clone, Copy)]
pub(super) enum ColumnWidth {
    /// As wide as its panels, or as the panel was left.
    Panels(Pixels),
    /// All the width the rest leaves: the column while the editor area is hidden
    /// ([`WorkspaceView::column_width`]), and its last panel then.
    Fill,
}

impl ColumnWidth {
    /// Size `element`, as wide as the column or the panel, to this.
    pub(super) fn apply<E: Styled>(self, element: E) -> E {
        match self {
            Self::Panels(width) => element.w(width).flex_none(),
            Self::Fill => element.flex_1().min_w_0(),
        }
    }
}

impl WorkspaceView {
    /// What a resizable group calls after a drag: `remember` keeps the size of its second
    /// panel (the bottom panel's height), saved with the next state write.
    pub(super) fn remember_size(&self, remember: impl Fn(&mut AppState, f32) + 'static) -> impl Fn(&Entity<ResizableState>, &mut Window, &mut App) + 'static {
        let state = self.state.clone();
        move |group, _, cx| {
            if let Some(size) = group.read(cx).sizes().get(1).filter(|size| **size > px(0.)) {
                remember(&mut state.borrow_mut(), f32::from(*size));
            }
        }
    }

    /// How wide the left column is: as its panels, or all the width the right panel
    /// leaves while the editor area is hidden, unless the column ends in the Projects
    /// panel, a list that leaves that width to the right panel; `None` while every panel
    /// of it is hidden.
    pub(super) fn column_width(&self, column: &Column) -> Option<ColumnWidth> {
        let total = column.width()?;
        let ends_in_projects = matches!(column.0.last(), Some((ColumnPanel::Projects, _)));
        Some(if self.editor_area_visible() || (ends_in_projects && self.right_panel_visible()) {
            ColumnWidth::Panels(total)
        } else {
            ColumnWidth::Fill
        })
    }

    /// Size `element`, the part of the title bar or the status bar right of the left
    /// column that is `column` wide: the rest of the bar, or, beside a column that fills
    /// the window, as wide as the right panel under it.
    pub(super) fn size_beside_column<E: Styled>(&self, column: Option<ColumnWidth>, element: E) -> E {
        match column {
            Some(ColumnWidth::Fill) if self.right_panel_visible() => element.w(self.right_panel_width()).flex_none(),
            Some(ColumnWidth::Fill) => element.flex_none(),
            _ => element.flex_1().min_w_0(),
        }
    }

    /// The left column: one panel holding the Lead, the Projects panel and the Chat
    /// panel that show, side by side, under one part of the title bar and over one part
    /// of the status bar. When it is to `Fill`, its last panel takes the width the
    /// others leave.
    pub(super) fn render_left_column(&self, column: &Column, width: ColumnWidth) -> Div {
        let shown = &column.0;
        let last = shown.len().saturating_sub(1);
        let panels = shown.iter().enumerate().map(|(ix, &(panel, panel_width))| {
            let slot = match width {
                ColumnWidth::Fill if ix == last => ColumnWidth::Fill,
                _ => ColumnWidth::Panels(panel_width),
            };
            // The splitter on the edge before it, which the column's last panel has
            // at its own edge: `render_column_splitter`.
            let before = ix.checked_sub(1).map(|previous| shown[previous].0.splitter());
            slot.apply(div().relative().h_full()).child(self.panel_view(panel)).children(before)
        });
        width.apply(h_flex().h_full()).children(panels)
    }

    /// The view of the column's panel `panel`.
    fn panel_view(&self, panel: ColumnPanel) -> AnyView {
        match panel {
            ColumnPanel::Lead => self.panels.lead.clone().into(),
            ColumnPanel::Projects => self.panels.projects.clone().into(),
            ColumnPanel::Chat => self.panels.chat.clone().into(),
        }
    }

    /// Right of the left column: the editor area over the bottom panel, and the right
    /// panel beside them as wide as it was left, whatever the window's width, as the
    /// left column's panels are; narrower only once the editor area has no width left,
    /// so it stays in the window, its splitter on its edge. While the editor area is
    /// hidden, the right panel takes all the width.
    pub(super) fn render_main(&self, show_terminal: bool, cx: &mut Context<Self>) -> Div {
        let editor_visible = self.editor_area_visible();
        let right_visible = self.right_panel_visible();
        let center = editor_visible.then(|| {
            let bottom_height = self.state.borrow().window.bottom_panel_height.map_or(px(240.), px);
            let center = v_resizable("center")
                .with_state(&self.center)
                .on_resize(self.remember_size(|state, height| state.window.bottom_panel_height = Some(height)))
                .child(resizable_panel().child(div().size_full().track_focus(&self.parts_focus.editor).child(self.render_editor_area(cx))))
                .child(resizable_panel().size(bottom_height).visible(show_terminal).child(div().size_full().track_focus(&self.parts_focus.terminals).child(self.render_terminal_panel(cx))));
            div().flex_1().min_w_0().h_full().child(center)
        });
        let right = right_visible.then(|| match editor_visible {
            true => {
                let splitter = div().absolute().top_0().bottom_0().left_0().w_0().child(side_panel::right_panel_splitter());
                self.render_sized_right_panel(cx).flex_shrink(1.).min_w(side_panel::RIGHT_PANEL_WIDTHS.start).child(splitter).into_any_element()
            }
            false => div().flex_1().min_w_0().h_full().child(self.render_focusable_right_panel(cx)).into_any_element(),
        });
        h_flex().flex_1().min_w_0().h_full().children(center).children(right)
    }

    /// The splitter on the left column's edge, from the top of the window to the status
    /// bar, over the title bar and the panels: it resizes the column's last panel, or,
    /// while the column fills the window, the right panel beside it. `None` with nothing
    /// beside the column.
    pub(super) fn render_column_splitter(&self, width: Option<ColumnWidth>, column: &Column) -> Option<Div> {
        let edge = div().absolute().top_0().bottom_0().w_0();
        match width? {
            ColumnWidth::Panels(total) => {
                let (last, _) = column.0.last()?;
                Some(edge.left(total).child(last.splitter()))
            }
            ColumnWidth::Fill if self.right_panel_visible() => Some(edge.right(self.right_panel_width()).child(side_panel::right_panel_splitter())),
            ColumnWidth::Fill => None,
        }
    }
}
