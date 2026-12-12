//! Block elements (U+2580–U+259F) drawn as rectangles that fill their cells, the way
//! terminals draw them. The font's glyphs are shorter than a row, so drawn as text
//! they leave gaps between rows and pictures made of them come apart.

use gpui_kit::{Bounds, Hsla, Pixels, TextRun, Window, fill, point, px, size};
use unicode_width::UnicodeWidthChar as _;

/// A block element on a row of the screen.
pub(super) struct BlockCell {
    pub column: usize,
    pub shape: Shape,
    pub color: Hsla,
}

/// The parts of its cell a block element fills.
pub(super) struct Shape {
    rects: Vec<CellRect>,
    /// The shades (░▒▓) fill the cell with a fainter color.
    opacity: f32,
}

/// A rectangle in a cell, in fractions of the cell's width and height.
#[derive(Clone, Copy)]
struct CellRect {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

const fn rect(x: f32, y: f32, width: f32, height: f32) -> CellRect {
    CellRect { x, y, width, height }
}

const FULL: CellRect = rect(0., 0., 1., 1.);
const UPPER_LEFT: u8 = 1;
const UPPER_RIGHT: u8 = 2;
const LOWER_LEFT: u8 = 4;
const LOWER_RIGHT: u8 = 8;
/// The quadrants of ▖▗▘▙▚▛▜▝▞▟ (U+2596–U+259F), in order.
const QUADRANTS: [u8; 10] = [
    LOWER_LEFT,
    LOWER_RIGHT,
    UPPER_LEFT,
    UPPER_LEFT | LOWER_LEFT | LOWER_RIGHT,
    UPPER_LEFT | LOWER_RIGHT,
    UPPER_LEFT | UPPER_RIGHT | LOWER_LEFT,
    UPPER_LEFT | UPPER_RIGHT | LOWER_RIGHT,
    UPPER_RIGHT,
    UPPER_RIGHT | LOWER_LEFT,
    UPPER_RIGHT | LOWER_LEFT | LOWER_RIGHT,
];

/// What `c` fills of its cell, when it is a block element.
fn shape(c: char) -> Option<Shape> {
    let code = c as u32;
    let rects = match c {
        '\u{2580}' => vec![rect(0., 0., 1., 0.5)],
        '\u{2581}'..='\u{2588}' => {
            let height = (code - 0x2580) as f32 / 8.;
            vec![rect(0., 1. - height, 1., height)]
        }
        '\u{2589}'..='\u{258F}' => vec![rect(0., 0., (0x2590 - code) as f32 / 8., 1.)],
        '\u{2590}' => vec![rect(0.5, 0., 0.5, 1.)],
        '\u{2591}'..='\u{2593}' => {
            return Some(Shape { rects: vec![FULL], opacity: (code - 0x2590) as f32 / 4. });
        }
        '\u{2594}' => vec![rect(0., 0., 1., 1. / 8.)],
        '\u{2595}' => vec![rect(7. / 8., 0., 1. / 8., 1.)],
        '\u{2596}'..='\u{259F}' => {
            let quadrants = QUADRANTS[(code - 0x2596) as usize];
            [(UPPER_LEFT, 0., 0.), (UPPER_RIGHT, 0.5, 0.), (LOWER_LEFT, 0., 0.5), (LOWER_RIGHT, 0.5, 0.5)]
                .into_iter()
                .filter(|(quadrant, _, _)| quadrants & quadrant != 0)
                .map(|(_, x, y)| rect(x, y, 0.5, 0.5))
                .collect()
        }
        _ => return None,
    };
    Some(Shape { rects, opacity: 1. })
}

/// Take the block elements out of a row's text, leaving a space in each of their
/// cells, and fit `runs` to the text left. Returns that text and the blocks, in
/// their runs' colors.
pub(super) fn take_blocks(text: String, runs: &mut [TextRun]) -> (String, Vec<BlockCell>) {
    if !text.chars().any(|c| shape(c).is_some()) {
        return (text, Vec::new());
    }
    let mut rest = String::with_capacity(text.len());
    let mut blocks = Vec::new();
    let mut chars = text.chars();
    let mut column = 0;
    for run in runs.iter_mut() {
        let (mut taken, run_start) = (0, rest.len());
        while taken < run.len {
            let Some(c) = chars.next() else {
                break;
            };
            taken += c.len_utf8();
            match shape(c) {
                Some(shape) => {
                    rest.push(' ');
                    blocks.push(BlockCell { column, shape, color: run.color });
                }
                None => rest.push(c),
            }
            column += c.width().unwrap_or(1).max(1);
        }
        run.len = rest.len() - run_start;
    }
    (rest, blocks)
}

/// Fill the cells of `blocks`, the blocks of each row from the top, on a grid at
/// `bounds`' origin. The edges fall on whole device pixels, so blocks side by side
/// meet without a seam.
pub(super) fn paint(blocks: &[Vec<BlockCell>], bounds: Bounds<Pixels>, cell_width: f32, line_height: f32, window: &mut Window) {
    let scale = window.scale_factor();
    let snap = |value: f32| (value * scale).round() / scale;
    let origin = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
    for (row, row_blocks) in blocks.iter().enumerate() {
        let top = origin.1 + row as f32 * line_height;
        for block in row_blocks {
            let left = origin.0 + block.column as f32 * cell_width;
            let color = block.color.opacity(block.shape.opacity);
            for part in &block.shape.rects {
                let (x0, x1) = (snap(left + part.x * cell_width), snap(left + (part.x + part.width) * cell_width));
                let (y0, y1) = (snap(top + part.y * line_height), snap(top + (part.y + part.height) * line_height));
                window.paint_quad(fill(Bounds::new(point(px(x0), px(y0)), size(px(x1 - x0), px(y1 - y0))), color));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{black, font, red};

    fn run(len: usize, color: Hsla) -> TextRun {
        TextRun { len, font: font("Cascadia Mono"), color, background_color: None, underline: None, strikethrough: None }
    }

    #[test]
    fn blocks_leave_spaces_and_runs_fit_the_text_left() {
        let mut runs = [run(1, black()), run("▐▛█".len(), red()), run(1, black())];
        let (text, blocks) = take_blocks("a▐▛█b".to_string(), &mut runs);
        assert_eq!(text, "a   b");
        assert_eq!(runs.map(|run| run.len), [1, 3, 1]);
        assert_eq!(blocks.iter().map(|block| block.column).collect::<Vec<_>>(), [1, 2, 3]);
        assert!(blocks.iter().all(|block| block.color == red()));
        assert_eq!(blocks[1].shape.rects.len(), 3);
    }

    #[test]
    fn wide_characters_take_two_columns() {
        let mut runs = [run("中▀".len(), black())];
        let (text, blocks) = take_blocks("中▀".to_string(), &mut runs);
        assert_eq!(text, "中 ");
        assert_eq!(blocks[0].column, 2);
    }
}
