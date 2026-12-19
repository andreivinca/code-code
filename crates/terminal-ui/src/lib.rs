//! The same terminal grid and key encoding on desktop and phone.
mod blocks;
mod colors;
mod keys;

use code_code_core::terminal::TerminalScreen;
use colors::to_hsla;
use gpui_kit::*;
pub use keys::key_to_bytes;
pub use alacritty_terminal::term::TermMode;

pub struct GridStyle {
    pub font: Font,
    pub font_size: Pixels,
    pub cell_width: f32,
    pub line_height: f32,
    pub foreground: Hsla,
    pub background: Hsla,
    pub selection: Hsla,
}

impl GridStyle {
    pub fn draw(self, screen: TerminalScreen, focused: bool) -> Div {
        let (default_fg, default_bg, selection_bg, font) = (self.foreground, self.background, self.selection, self.font);
        let (rows, blocks): (Vec<_>, Vec<_>) = screen
            .lines
            .into_iter()
            .map(|line| {
                let mut runs: Vec<TextRun> = line
                    .runs
                    .iter()
                    .map(|run| {
                        let mut fg = to_hsla(run.fg, default_fg, default_bg);
                        let mut bg = to_hsla(run.bg, default_fg, default_bg);
                        if run.style.dim {
                            fg = fg.opacity(0.7);
                        }
                        if run.style.selected {
                            bg = selection_bg;
                        }
                        if run.style.cursor && focused {
                            fg = default_bg;
                            bg = default_fg;
                        }
                        let mut run_font = font.clone();
                        if run.style.bold {
                            run_font.weight = FontWeight::BOLD;
                        }
                        if run.style.italic {
                            run_font.style = FontStyle::Italic;
                        }
                        let background = (bg != default_bg).then_some(bg);
                        let underline = (run.style.underline || (run.style.cursor && !focused))
                            .then(|| UnderlineStyle { thickness: px(1.), color: Some(fg), wavy: false });
                        TextRun { len: run.len, font: run_font, color: fg, background_color: background, underline, strikethrough: None }
                    })
                    .collect();
                let (text, blocks) = blocks::take_blocks(line.text, &mut runs);
                ((text, runs), blocks)
            })
            .unzip();

        let cell_width = self.cell_width;
        let line_height = self.line_height;
        div().relative().size_full().overflow_hidden()
            .children(rows.into_iter().map(|(text, runs)| {
                let element: AnyElement = if text.is_empty() {
                    div().h(px(line_height)).into_any_element()
                } else {
                    div()
                        .h(px(line_height))
                        .text_size(self.font_size)
                        .line_height(px(line_height))
                        .whitespace_nowrap()
                        .child(StyledText::new(text).with_runs(runs))
                        .into_any_element()
                };
                element
            }))
            .child(
                canvas(|_, _, _| {}, move |bounds, _, window, _| {
                    blocks::paint(&blocks, bounds, cell_width, line_height, window);
                })
                .absolute()
                .size_full(),
            )
    }
}
