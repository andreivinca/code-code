//! Drawing the window: its bars, its panels, and what is open over them.

use code_code_core::plugin::remote::Connection;
use code_code_tui_kit::theme;
use ratatui::Frame;
use ratatui::layout::Rect;

use super::App;
use crate::bars::{self, StatusBar, TitleBar};
use crate::layout::{Layout, Panel};
use crate::overlays::Overlay;
use crate::ui::{Painter, Spot};

impl App {
    pub(super) fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();
        let bottom = self.view().is_some_and(|view| view.handle.read().bottom_panel_visible());
        self.layout = Layout::new(&self.ide.read().window(), bottom, self.focus, area);
        let mut hits = std::mem::take(&mut self.hits);
        hits.clear();
        let mut painter = Painter { buffer: frame.buffer_mut(), hits: &mut hits, pointer: self.pointer, caret: None };
        painter.fill(area, theme::BACKGROUND);
        self.draw_bars(&mut painter);
        for (panel, area) in self.layout.panels.clone() {
            self.draw_panel(panel, area, &mut painter);
            if self.has_keyboard(panel) {
                theme::shade_focused(painter.buffer, area);
            }
        }
        self.draw_splitters(&mut painter);
        self.toasts.draw(&mut painter, area);
        self.draw_overlays(&mut painter, area);
        let caret = painter.caret;
        self.colors.limit(painter.buffer);
        self.hits = hits;
        if let Some(caret) = caret {
            frame.set_cursor_position(caret);
        }
    }

    fn draw_bars(&mut self, painter: &mut Painter) {
        let layout = &self.layout;
        let ide = self.ide.read();
        let Some(view) = self.shown.and_then(|id| self.workspaces.get(&id)) else {
            return;
        };
        let state = view.handle.read();
        bars::title::draw(painter, &TitleBar { area: layout.title, column_end: layout.column_end(), state: &*state, switch: self.chats.switch() });
        let mcp_port = ide.mcp_port();
        let caret = view.documents.caret(&*state);
        // The start page is this process's own, which says nothing of the core behind it.
        let connection = match (view.handle.connection(), ide.core()) {
            (Connection::Online, Some(core)) => core.connection(),
            (connection, _) => connection,
        };
        bars::status::draw(painter, &StatusBar { layout, window: &ide.window(), connection, state: &*state, mcp_port, caret });
    }

    /// Whether the keys go to `panel`: it has the focus, and nothing is open over it.
    fn has_keyboard(&self, panel: Panel) -> bool {
        self.focus == panel && self.overlay.is_none() && self.prompts.is_empty()
    }

    fn draw_panel(&mut self, panel: Panel, area: Rect, painter: &mut Painter) {
        let has_keyboard = self.has_keyboard(panel);
        if panel == Panel::Projects {
            return self.projects.draw(painter, area, has_keyboard, &self.ide.read(), &self.looks, &self.chats);
        }
        if panel == Panel::Chat {
            let git = self.view().map(|view| view.git()).unwrap_or_default();
            if let Some(chat) = self.chats.chat_in(panel) {
                chat.store.git = git;
            }
        }
        if matches!(panel, Panel::Lead | Panel::Chat) {
            return self.chats.draw(painter, panel, area, has_keyboard);
        }
        if let Some(notice) = self.notice().filter(|_| panel == Panel::Editor) {
            return notice.draw(painter, area, has_keyboard);
        }
        let window = self.ide.read().window().clone();
        let Some(view) = self.shown.and_then(|id| self.workspaces.get_mut(&id)) else {
            return;
        };
        match panel {
            Panel::Editor => view.draw_documents(painter, area, has_keyboard),
            Panel::Bottom => view.draw_bottom(painter, area, has_keyboard),
            Panel::Right => view.draw_right(painter, area, has_keyboard, &window),
            Panel::Lead | Panel::Chat | Panel::Projects => {}
        }
    }

    /// Draw the lines between the panels, brighter beside the one that has the keyboard.
    fn draw_splitters(&self, painter: &mut Painter) {
        let focused = self.layout.area(self.focus);
        for (splitter, line) in &self.layout.splitters {
            let is_level = *splitter == Panel::Bottom;
            let grown = match is_level {
                true => Rect { y: line.y.saturating_sub(1), height: 3, ..*line },
                false => Rect { x: line.x.saturating_sub(1), width: 3, ..*line },
            };
            let color = match painter.is_hovered(*line) || focused.is_some_and(|area| area.intersects(grown)) {
                true => theme::ACCENT,
                false => theme::BORDER,
            };
            let symbol = match is_level {
                true => "─",
                false => "│",
            };
            for position in line.positions() {
                painter.text(position.x, position.y, 1, symbol, color);
            }
            painter.hits.add(*line, Spot::Splitter(*splitter));
        }
    }

    fn draw_overlays(&mut self, painter: &mut Painter, area: Rect) {
        match &mut self.overlay {
            Some(Overlay::Menu(menu)) => menu.draw(painter, area),
            Some(Overlay::Palette(palette)) => palette.draw(painter, area),
            Some(Overlay::Threads(threads)) => threads.draw(painter, area, &self.chats),
            Some(Overlay::Form(form)) => form.draw(painter, area),
            Some(Overlay::Labels(labels)) => labels.draw(painter),
            None => {}
        }
        if let Some(prompt) = self.prompts.front() {
            prompt.draw(painter, area);
        }
    }
}
