//! Rows under the row they belong to, on the branches of a line that comes down from it.

use gpui_kit::component::v_flex;
use gpui_kit::{AnyElement, Div, Hsla, ParentElement as _, Pixels, Styled as _, div, px};

/// How thick the line is.
pub const BRANCH_LINE: Pixels = px(2.);

/// How much of the muted color the line has over the surface it is on.
const LINE_OPACITY: f32 = 0.3;

/// The space between the line and the rows beside it.
const BRANCH_GAP: Pixels = px(16.);

/// The rounding of the corner in which the line turns towards a row.
const BRANCH_RADIUS: Pixels = px(10.);

/// How far the line goes towards a row, which leaves some room before it.
const BRANCH_REACH: Pixels = px(12.);

/// The space above each row.
const BRANCH_ROW_GAP: Pixels = px(4.);

/// What is on one branch of a tree: a row, with its own tree under it if it has one.
pub struct Branch {
    pub content: AnyElement,
    /// The height of its first row, to whose middle the line goes.
    pub row_height: Pixels,
}

/// `branches` on `surface`, beside a line in a shade of `muted`, which goes down from
/// `rise` above the top, over the row there, and turns in a rounded corner towards each,
/// ending at the last. The caller sets it in, for the line to come from the middle of the
/// icon of the row above.
pub fn tree(branches: Vec<Branch>, rise: Pixels, surface: Hsla, muted: Hsla) -> Div {
    tree_part(branches, false, rise, surface, muted)
}

/// A [`tree`] whose line, when it `goes_on`, continues past the last of `branches` to the
/// part put right under this one, for a tree whose rows are in more than one element.
pub fn tree_part(branches: Vec<Branch>, goes_on: bool, rise: Pixels, surface: Hsla, muted: Hsla) -> Div {
    // Opaque: the pieces of the line overlap, which would show through a translucent color.
    let color = surface.blend(muted.opacity(LINE_OPACITY));
    let last = branches.len().saturating_sub(1);
    let rows = branches.into_iter().enumerate().map(|(ix, branch)| {
        let turn = BRANCH_ROW_GAP + branch.row_height / 2.;
        // GPUI rounds a corner by at most half its box, so the box is wider than what shows of it.
        let rounded = div().w(BRANCH_RADIUS * 2.).h_full().border_l(BRANCH_LINE).border_b(BRANCH_LINE).border_color(color).rounded_bl(BRANCH_RADIUS);
        let corner = div().absolute().top_0().left_0().w(BRANCH_REACH).h(turn).overflow_hidden().child(rounded);
        let onwards = (ix < last || goes_on).then(|| div().absolute().top(turn - BRANCH_RADIUS).bottom_0().left_0().w(BRANCH_LINE).bg(color));
        div().relative().pt(BRANCH_ROW_GAP).pl(BRANCH_GAP).child(corner).children(onwards).child(branch.content)
    });
    let stem = div().absolute().top(-rise).left_0().w(BRANCH_LINE).h(rise).bg(color);
    v_flex().relative().child(stem).children(rows)
}
