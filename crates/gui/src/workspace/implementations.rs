//! Go to Implementation (Ctrl+F12), as Visual Studio does it: a symbol with one
//! implementation opens it, one with several lists them to choose from.

use code_code_core::workspace::{Command, Definition, Reply};
use gpui_kit::*;

use super::WorkspaceView;
use crate::panels::implementations::ImplementationsPalette;

impl WorkspaceView {
    /// Ctrl+F12: go to what implements the symbol at the active editor's caret.
    pub(super) fn go_to_implementation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, position)) = self.caret_symbol(cx) else {
            return;
        };
        self.send_then(Command::Implementations { path, position }, window, cx, |this, reply, window, cx| {
            if let Reply::Implementations(implementations) = reply {
                this.show_implementations(implementations, window, cx);
            }
        });
    }

    /// Open the one implementation, or list them when there are several.
    fn show_implementations(&mut self, implementations: Vec<Definition>, window: &mut Window, cx: &mut Context<Self>) {
        match implementations.as_slice() {
            [] => {
                drop(self.model.send(Command::SetStatus { status: "No implementations found".to_string() }));
            }
            [implementation] => self.open_implementation(implementation, window, cx),
            _ => {
                let palette = ImplementationsPalette::new(implementations);
                self.show_palette(palette, |this, implementation, window, cx| this.open_implementation(implementation, window, cx), window, cx);
            }
        }
    }

    fn open_implementation(&mut self, implementation: &Definition, window: &mut Window, cx: &mut Context<Self>) {
        let command = Command::OpenAt { path: implementation.path.clone(), line: implementation.line as usize, column: implementation.column as usize };
        self.show_file(command, window, cx);
    }
}
