//! The lines the tree of the Projects panel draws beside its rows, one for each level
//! around a row, and how far in they push it.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

/// The space before the rows of the tree's root level.
const INSET: Pixels = px(12.);
/// How much further in the rows of each level start than those of the level around it.
const LEVEL_WIDTH: Pixels = px(24.);
/// How far after its level's start a level's line runs: under the middle of an avatar.
const LINE_OFFSET: Pixels = px(16.);
/// How long a row's branch off its level's line is.
const BRANCH_LENGTH: Pixels = px(6.);

/// What the tree draws beside a row for one level around it.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Guide {
    /// The level's line passes by: its machine has rows further down.
    Pass,
    /// Nothing: its machine has no rows further down.
    Blank,
    /// The row's own branch off its machine's line, which goes on further down.
    Branch,
    /// The row's own branch, its machine's last row, where the line ends.
    LastBranch,
}

impl Guide {
    /// What the level draws beside the rows under the row it is beside.
    pub(super) fn below(self) -> Guide {
        match self {
            Guide::Pass | Guide::Branch => Guide::Pass,
            Guide::Blank | Guide::LastBranch => Guide::Blank,
        }
    }
}

/// The guides of a row of a level whose rows carry `around` (`None` at the root, which has
/// no line), the `last` of its level or not.
pub(super) fn branch(around: Option<&[Guide]>, last: bool) -> Vec<Guide> {
    let Some(around) = around else {
        return Vec::new();
    };
    let own = match last {
        true => Guide::LastBranch,
        false => Guide::Branch,
    };
    around.iter().copied().chain([own]).collect()
}

/// The dashed lines of `guides` beside a row: each level's line runs under the avatar of
/// the machine of that level.
pub(super) fn lines(guides: &[Guide], cx: &App) -> Vec<Div> {
    let color = cx.theme().muted_foreground.opacity(0.5);
    let line = |level: usize| div().absolute().left(indent(level) + LINE_OFFSET).w(px(0.)).border_l_1().border_dashed().border_color(color);
    let branch = |level: usize| div().absolute().left(indent(level) + LINE_OFFSET).top(relative(0.5)).w(BRANCH_LENGTH).h(px(0.)).border_t_1().border_dashed().border_color(color);
    guides
        .iter()
        .enumerate()
        .flat_map(|(level, guide)| match guide {
            Guide::Blank => Vec::new(),
            Guide::Pass => vec![line(level).top_0().bottom_0()],
            Guide::Branch => vec![line(level).top_0().bottom_0(), branch(level)],
            Guide::LastBranch => vec![line(level).top_0().h(relative(0.5)), branch(level)],
        })
        .collect()
}

/// How far in the rows `depth` levels into the tree start: past the lines of the levels
/// around them.
pub(super) fn indent(depth: usize) -> Pixels {
    INSET + LEVEL_WIDTH * depth
}
