//! The native keyboard owns only its uncommitted composition. Committed
//! text goes to the PTY, including when the remote program disables echo.

use std::ops::Range;
use gpui_kit::*;
use code_code_core::workspace::TerminalAction;
use super::TerminalScreen;

impl TerminalScreen {
    // UIKit computes Backspace by deleting the character before its
    // selection. Give it the visible prefix of the cursor row, never a
    // local history of keystrokes (which could include hidden passwords).
    fn input_context(&self) -> &str {
        if cfg!(target_os = "ios") && self.composing.is_empty() {
            for line in &self.grid.lines {
                let mut offset = 0;
                for run in &line.runs {
                    if run.style.cursor {
                        return line.text.get(..offset).unwrap_or_default();
                    }
                    offset += run.len;
                }
            }
        }
        &self.composing
    }

    fn commit(&mut self, text: &str, cx: &mut Context<Self>) {
        self.composing.clear();
        if text.is_empty() {
            return;
        }
        if self.control && text.len() == 1 {
            let key = if text == " " {
                "space".into()
            } else {
                text.to_lowercase()
            };
            self.key(Keystroke { key, key_char: Some(text.into()), modifiers: Modifiers::default() }, cx);
        } else if text == "\n" || text == "\r" {
            self.act(TerminalAction::Type(vec![b'\r']), cx);
        } else if text.chars().count() > 1 {
            self.act(TerminalAction::Paste(text.into()), cx);
        } else {
            self.act(TerminalAction::Type(text.as_bytes().to_vec()), cx);
        }
        cx.notify();
    }
}

impl EntityInputHandler for TerminalScreen {
    fn text_input_configuration(&mut self, _: &mut Window, _: &mut Context<Self>) -> TextInputConfiguration {
        TextInputConfiguration {
            autocorrect: false, suggestions: false, autocapitalize: Autocapitalize::None, input_action: TextInputAction::Send,
        }
    }

    fn text_for_range(&mut self, range: Range<usize>, adjusted: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let units: Vec<_> = self.input_context().encode_utf16().collect();
        let end = range.end.min(units.len());
        let range = range.start.min(end)..end;
        *adjusted = Some(range.clone());
        Some(String::from_utf16_lossy(&units[range]))
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.input_context().encode_utf16().count())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let end = self.input_context().encode_utf16().count();
        Some(UTF16Selection { range: end..end, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.composing.is_empty()).then(|| 0..self.composing.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let text = std::mem::take(&mut self.composing);
        self.commit(&text, cx);
    }

    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        if text.is_empty() && self.composing.is_empty() && range.is_some_and(|range| !range.is_empty()) {
            self.act(TerminalAction::Type(vec![0x7f]), cx);
        } else {
            self.commit(text, cx);
        }
    }

    fn replace_and_mark_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: Option<Range<usize>>, _: &mut Window, cx: &mut Context<Self>) {
        self.composing = text.into();
        cx.notify();
    }

    fn bounds_for_range(&mut self, _: Range<usize>, bounds: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        Some(bounds)
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}
