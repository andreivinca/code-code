//! The text a command prints, which grows at its end while it does, and whose start goes once it
//! is long.

use code_code_core::workspace::TestOutputChange;
use gpui_kit::component::input::EditorState;
use gpui_kit::{Context, Window};

use crate::source_editor;

/// How far down the end of a text is at most.
const END: f64 = f32::MIN as f64;

/// An editor for what a command prints, which the user only reads.
pub fn output_editor(window: &mut Window, cx: &mut Context<EditorState>) -> EditorState {
    let mut editor = source_editor("text", String::new(), window, cx).scroll_beyond_last_line(Some(0));
    editor.set_readonly(true, cx);
    editor
}

/// Change the text of `editor`, an [`output_editor`]: what is selected stays so, and the lines
/// shown stay in place, or are the last ones again when they were.
pub fn change_output(editor: &mut EditorState, change: TestOutputChange, window: &mut Window, cx: &mut Context<EditorState>) {
    let TestOutputChange { dropped, added } = change;
    let scrolled = match is_at_end(editor) {
        true => END,
        false => editor.scroll_y_f64(),
    };
    let (selected, is_reversed) = (editor.selected_range(), editor.is_selection_reversed());
    let end = editor.text().len();
    editor.replace_ranges([(0..dropped, ""), (end..end, added.as_str())], window, cx);
    editor.set_selected_range_with_direction(selected.start.saturating_sub(dropped)..selected.end.saturating_sub(dropped), is_reversed, cx);
    editor.set_scroll_y_f64(scrolled, cx);
}

/// Whether the last line of `editor` shows, or nothing was drawn yet.
fn is_at_end(editor: &EditorState) -> bool {
    editor.line_height().is_none_or(|line| {
        let below = editor.content_height_f64() + editor.scroll_y_f64() - f64::from(editor.input_bounds().size.height);
        below < f64::from(line)
    })
}

#[cfg(test)]
mod tests {
    use code_code_core::workspace::TestOutputChange;
    use gpui_kit::component::input::{Editor, EditorState};
    use gpui_kit::{AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _, TestAppContext, VisualTestContext, Window, div, px};

    use super::change_output;

    struct Shown(Entity<EditorState>);

    impl Render for Shown {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().h(px(200.)).w(px(400.)).child(Editor::new(&self.0).readonly(true).bordered(false).size_full())
        }
    }

    #[gpui_kit::test]
    fn an_output_stays_at_its_end_unless_the_user_scrolled_up(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (view, cx) = cx.add_window_view(|window, cx| Shown(cx.new(|cx| EditorState::new(window, cx).scroll_beyond_last_line(Some(0)))));
        let editor = view.read_with(cx, |shown, _| shown.0.clone());
        let change = |dropped: usize, lines: usize, cx: &mut VisualTestContext| {
            let added = "a line\n".repeat(lines);
            editor.update_in(cx, |editor, window, cx| change_output(editor, TestOutputChange { dropped, added }, window, cx));
            cx.run_until_parked();
        };
        let rows = |cx: &mut VisualTestContext| editor.read_with(cx, |editor, _| editor.visible_row_range().unwrap());
        change(0, 100, cx);
        assert!(rows(cx).end >= 100, "{:?}", rows(cx));
        change(0, 100, cx);
        assert!(rows(cx).end >= 200, "{:?}", rows(cx));

        editor.update(cx, |editor, cx| {
            editor.set_selected_range(14..20, cx);
            editor.set_scroll_y_f64(0., cx);
        });
        cx.run_until_parked();
        change(7, 100, cx);
        assert_eq!(rows(cx).start, 0, "the lines read stay in place");
        editor.read_with(cx, |editor, _| assert_eq!((editor.selected_range(), editor.text().len()), (7..13, 299 * 7)));
    }
}
