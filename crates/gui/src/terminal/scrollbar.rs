//! The terminal's scrollbar: the design system's own, over output that lives in
//! the engine. The view tells [`TerminalScroll`] how far back the output goes and
//! where it is scrolled to; dragging the thumb scrolls the terminal there.

use std::cell::Cell;
use std::rc::Rc;

use code_code_core::events::TerminalId;
use code_code_core::handle::WeakWorkspaceHandle;
use code_code_core::workspace::{Command, TerminalAction};
use gpui_kit::component::scroll::ScrollbarHandle;
use gpui_kit::*;

/// How far back a terminal's output goes and where its view is, in lines.
#[derive(Clone, Copy, Default)]
struct Extent {
    /// Lines on the screen.
    lines: usize,
    /// Lines kept above the screen.
    history: usize,
    /// Lines the view is scrolled back from the bottom.
    scrolled_back: usize,
}

/// A terminal's output as a scrollbar sees it: a column of lines, the screen a
/// window onto it.
#[derive(Clone)]
pub(super) struct TerminalScroll {
    workspace: WeakWorkspaceHandle,
    id: TerminalId,
    /// Where the terminal's lines are drawn, as last laid out.
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    extent: Rc<Cell<Extent>>,
    line_height: Pixels,
}

impl TerminalScroll {
    pub(super) fn new(workspace: WeakWorkspaceHandle, id: TerminalId, bounds: Rc<Cell<Option<Bounds<Pixels>>>>, line_height: Pixels) -> Self {
        Self { workspace, id, bounds, extent: Rc::default(), line_height }
    }

    /// The output as the terminal shows it now.
    pub(super) fn update(&self, lines: usize, history: usize, scrolled_back: usize) {
        self.extent.set(Extent { lines, history, scrolled_back });
    }
}

impl ScrollbarHandle for TerminalScroll {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.bounds.get().unwrap_or_default()
    }

    fn offset(&self) -> Point<Pixels> {
        let extent = self.extent.get();
        point(px(0.), -(self.line_height * (extent.history - extent.scrolled_back) as f32))
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let mut extent = self.extent.get();
        let top = (f32::from(-offset.y) / f32::from(self.line_height)).round().clamp(0., extent.history as f32) as usize;
        let scrolled_back = extent.history - top;
        let lines = scrolled_back as i32 - extent.scrolled_back as i32;
        if lines == 0 {
            return;
        }
        extent.scrolled_back = scrolled_back;
        self.extent.set(extent);
        if let Some(workspace) = self.workspace.upgrade() {
            drop(workspace.send(Command::Terminal { id: self.id, action: TerminalAction::Scroll(lines) }));
        }
    }

    fn content_size(&self) -> Size<Pixels> {
        let extent = self.extent.get();
        let width = self.bounds.get().map_or(px(0.), |bounds| bounds.size.width);
        size(width, self.line_height * (extent.history + extent.lines) as f32)
    }
}
