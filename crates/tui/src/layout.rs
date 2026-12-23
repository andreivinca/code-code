//! Where each panel is on the screen. The sizes are those the desktop remembers, in its
//! pixels, so both programs lay a window out alike: a cell stands for a character of the
//! desktop's terminal.

pub use code_code_core::state::Panel;
use code_code_core::state::{Side, WindowState};
use ratatui::layout::{Position, Rect};

/// The pixels of the desktop a cell stands for.
const CELL_WIDTH: f32 = 8.;
const CELL_HEIGHT: f32 = 18.;

/// The fewest columns the editor area keeps while the other panels show.
const MIN_EDITOR_WIDTH: u16 = 30;
/// The fewest rows of the documents over the bottom panel, and of the bottom panel.
const MIN_EDITOR_HEIGHT: u16 = 3;
const MIN_BOTTOM_HEIGHT: u16 = 3;

/// How many columns, and rows, a key moves an edge of a panel.
const EDGE_COLUMNS: u16 = 4;
const EDGE_ROWS: u16 = 2;

/// How wide a panel may be, in columns, and how wide it is until the user resizes it.
struct Widths {
    min: u16,
    max: u16,
    initial: u16,
}

/// What a splitter resizes: the width of a panel, or the height of the bottom one.
pub type Splitter = Panel;

/// Which panels give way first when the terminal is too narrow for all of them.
const LEAST_NEEDED: [Panel; 5] = [Panel::Lead, Panel::Right, Panel::Projects, Panel::Chat, Panel::Editor];

/// Where everything is, for a window of one size.
#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub title: Rect,
    pub status: Rect,
    /// The panels that show, from left to right, the bottom panel after the editor.
    pub panels: Vec<(Panel, Rect)>,
    pub splitters: Vec<(Splitter, Rect)>,
}

/// A panel beside others, while its width is being decided.
struct Slot {
    panel: Panel,
    width: u16,
    min: u16,
}

impl Widths {
    fn of(panel: Panel) -> Self {
        match panel {
            Panel::Lead => Widths { min: 25, max: 150, initial: 44 },
            Panel::Projects => Widths { min: 18, max: 75, initial: 32 },
            Panel::Chat => Widths { min: 36, max: 150, initial: 56 },
            Panel::Editor | Panel::Bottom => Widths { min: MIN_EDITOR_WIDTH, max: u16::MAX, initial: MIN_EDITOR_WIDTH },
            Panel::Right => Widths { min: 22, max: 150, initial: 36 },
        }
    }
}

impl Slot {
    /// `panel` with the width `window` remembers for it, in columns.
    fn of(panel: Panel, window: &WindowState) -> Self {
        let saved = match panel {
            Panel::Lead => window.lead_width,
            Panel::Projects => window.projects_width,
            Panel::Chat => window.chat_width,
            Panel::Right => window.right_panel_width,
            Panel::Editor | Panel::Bottom => None,
        };
        let Widths { min, max, initial } = Widths::of(panel);
        let width = saved.map_or(initial, |pixels| (pixels / CELL_WIDTH).round() as u16).clamp(min, max);
        Self { panel, width, min }
    }
}

impl Layout {
    /// Lay `window` out in `area`; `bottom` says whether the project shown shows its bottom
    /// panel. Panels that do not fit are left out, the one with the `focus` never.
    pub fn new(window: &WindowState, bottom: bool, focus: Panel, area: Rect) -> Self {
        let title = Rect { height: 1.min(area.height), ..area };
        let status = Rect { y: area.bottom().saturating_sub(1), height: 1.min(area.height), ..area };
        let body = Rect { y: area.y + 1, height: area.height.saturating_sub(2), ..area };
        let slots = Panel::visible(window, false).into_iter().map(|panel| Slot::of(panel, window));
        let focus = match focus {
            Panel::Bottom => Panel::Editor,
            other => other,
        };
        let slots = fit(slots.collect(), body.width, focus);
        let mut layout = Self { title, status, panels: Vec::new(), splitters: Vec::new() };
        let mut x = body.x;
        for (ix, slot) in slots.iter().enumerate() {
            if ix > 0 {
                // The editor has no width of its own: beside it, the right panel is resized.
                let splitter = match slots[ix - 1].panel {
                    Panel::Editor => slot.panel,
                    panel => panel,
                };
                layout.splitters.push((splitter, Rect { x, width: 1, ..body }));
                x += 1;
            }
            let area = Rect { x, width: slot.width, ..body };
            x += slot.width;
            match slot.panel {
                Panel::Editor if bottom => layout.stack(window, area),
                panel => layout.panels.push((panel, area)),
            }
        }
        layout
    }

    /// Put the editor over the bottom panel in `area`.
    fn stack(&mut self, window: &WindowState, area: Rect) {
        let saved = (window.bottom_panel_height.unwrap_or(240.) / CELL_HEIGHT).round() as u16;
        let most = area.height.saturating_sub(MIN_EDITOR_HEIGHT + 1);
        let height = saved.max(MIN_BOTTOM_HEIGHT).min(most);
        let editor = Rect { height: area.height - height - 1.min(area.height - height), ..area };
        self.panels.push((Panel::Editor, editor));
        self.splitters.push((Panel::Bottom, Rect { y: editor.bottom(), height: 1.min(area.height), ..area }));
        self.panels.push((Panel::Bottom, Rect { y: area.bottom() - height, height, ..area }));
    }

    pub fn area(&self, panel: Panel) -> Option<Rect> {
        self.panels.iter().find(|(shown, _)| *shown == panel).map(|(_, area)| *area)
    }

    /// The column after the left column's panels: where the documents' tabs start.
    pub fn column_end(&self) -> u16 {
        let in_column = |panel: Panel| matches!(panel, Panel::Lead | Panel::Projects | Panel::Chat);
        self.panels.iter().filter(|(panel, _)| in_column(*panel)).map(|(_, area)| area.right()).max().unwrap_or(self.title.x)
    }

    /// Have `window` remember that the edge of `panel` moved a step towards `side`
    /// ([`Panel::edge`]).
    pub fn move_edge(&self, panel: Panel, side: Side, window: &mut WindowState) {
        let shown: Vec<Panel> = self.panels.iter().map(|(panel, _)| *panel).collect();
        let Some(before) = panel.edge(side, &shown).and_then(|(before, _)| self.area(before)) else {
            return;
        };
        let at = match side {
            Side::Left | Side::Right => Position { x: before.right(), y: before.y },
            Side::Up | Side::Down => Position { x: before.x, y: before.bottom() },
        };
        let Some((splitter, _)) = self.splitters.iter().find(|(_, line)| line.contains(at)) else {
            return;
        };
        let to = match side {
            Side::Left => Position { x: at.x.saturating_sub(EDGE_COLUMNS), ..at },
            Side::Right => Position { x: at.x + EDGE_COLUMNS, ..at },
            Side::Up => Position { y: at.y.saturating_sub(EDGE_ROWS), ..at },
            Side::Down => Position { y: at.y + EDGE_ROWS, ..at },
        };
        self.drag(*splitter, to.x, to.y, window);
    }

    /// Have `window` remember that `splitter` was dragged to `column`, `row`.
    pub fn drag(&self, splitter: Splitter, column: u16, row: u16, window: &mut WindowState) {
        let Some(area) = self.area(splitter) else {
            return;
        };
        if splitter == Panel::Bottom {
            let height = area.bottom().saturating_sub(row + 1).max(MIN_BOTTOM_HEIGHT);
            window.bottom_panel_height = Some(f32::from(height) * CELL_HEIGHT);
            return;
        }
        let Widths { min, max, .. } = Widths::of(splitter);
        let width = match splitter {
            Panel::Right => area.right().saturating_sub(column + 1),
            _ => column.saturating_sub(area.x),
        };
        let pixels = Some(f32::from(width.clamp(min, max)) * CELL_WIDTH);
        match splitter {
            Panel::Lead => window.lead_width = pixels,
            Panel::Projects => window.projects_width = pixels,
            Panel::Chat => window.chat_width = pixels,
            Panel::Right => window.right_panel_width = pixels,
            Panel::Editor | Panel::Bottom => {}
        }
    }
}

/// Make `slots`, with a splitter between each two, exactly `width` wide: panels too wide
/// together get narrower, the widest first; those that still do not fit are left out, but
/// the one with the `focus`; and what is left over goes to the editor, else to the last one.
fn fit(mut slots: Vec<Slot>, width: u16, focus: Panel) -> Vec<Slot> {
    let total = |slots: &[Slot], size: fn(&Slot) -> u16| slots.iter().map(size).fold(0, u16::saturating_add).saturating_add(slots.len().saturating_sub(1) as u16);
    while total(&slots, |slot| slot.min) > width {
        let Some(ix) = LEAST_NEEDED.iter().filter(|panel| **panel != focus).find_map(|panel| slots.iter().position(|slot| slot.panel == *panel)) else {
            break;
        };
        slots.remove(ix);
    }
    if slots.is_empty() {
        return slots;
    }
    while total(&slots, |slot| slot.width) > width {
        let Some(widest) = slots.iter_mut().filter(|slot| slot.width > slot.min).max_by_key(|slot| slot.width - slot.min) else {
            // One panel in less than its least width.
            slots[0].width = width;
            break;
        };
        widest.width -= 1;
    }
    let left = width - total(&slots, |slot| slot.width);
    let last = slots.len() - 1;
    let filler = slots.iter().position(|slot| slot.panel == Panel::Editor).unwrap_or(last);
    slots[filler].width += left;
    slots
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window() -> WindowState {
        WindowState { chat_shown: true, ..WindowState::default() }
    }

    fn lay_out(window: &WindowState, width: u16, focus: Panel) -> Layout {
        Layout::new(window, true, focus, Rect::new(0, 0, width, 50))
    }

    fn shown(layout: &Layout) -> Vec<Panel> {
        layout.panels.iter().map(|(panel, _)| *panel).collect()
    }

    #[test]
    fn the_panels_fill_the_window_side_by_side() {
        let layout = lay_out(&window(), 260, Panel::Editor);
        assert_eq!(shown(&layout), [Panel::Lead, Panel::Projects, Panel::Chat, Panel::Editor, Panel::Bottom, Panel::Right]);
        assert_eq!(layout.area(Panel::Right).unwrap().right(), 260);
        let (editor, bottom) = (layout.area(Panel::Editor).unwrap(), layout.area(Panel::Bottom).unwrap());
        assert_eq!((editor.bottom() + 1, bottom.bottom()), (bottom.y, 49));
    }

    #[test]
    fn a_narrow_window_leaves_panels_out_but_not_the_focused_one() {
        assert_eq!(shown(&lay_out(&window(), 80, Panel::Editor)), [Panel::Chat, Panel::Editor, Panel::Bottom]);
        assert!(shown(&lay_out(&window(), 80, Panel::Lead)).contains(&Panel::Lead));
        assert_eq!(shown(&lay_out(&window(), 20, Panel::Right)), [Panel::Right]);
        assert_eq!(lay_out(&window(), 20, Panel::Right).area(Panel::Right).unwrap().width, 20);
    }

    #[test]
    fn without_the_editor_area_the_right_panel_takes_its_width() {
        let window = WindowState { editor_area_hidden: true, lead_hidden: true, chat_shown: false, ..WindowState::default() };
        let layout = lay_out(&window, 120, Panel::Projects);
        assert_eq!(shown(&layout), [Panel::Projects, Panel::Right]);
        assert_eq!(layout.area(Panel::Right).unwrap().right(), 120);
    }

    #[test]
    fn a_key_moves_the_edge_of_the_panel_with_the_keyboard() {
        let mut window = window();
        let mut sizes = |panel: Panel, side: Side, resized: Panel| {
            let before = lay_out(&window, 260, panel).area(resized).unwrap();
            lay_out(&window, 260, panel).move_edge(panel, side, &mut window);
            let after = lay_out(&window, 260, panel).area(resized).unwrap();
            (i32::from(after.width) - i32::from(before.width), i32::from(after.height) - i32::from(before.height))
        };
        assert_eq!(sizes(Panel::Projects, Side::Right, Panel::Projects), (4, 0));
        assert_eq!(sizes(Panel::Projects, Side::Left, Panel::Projects), (-4, 0));
        assert_eq!(sizes(Panel::Right, Side::Left, Panel::Right), (4, 0));
        assert_eq!(sizes(Panel::Editor, Side::Right, Panel::Right), (-4, 0));
        assert_eq!(sizes(Panel::Editor, Side::Up, Panel::Bottom), (0, 2));
        assert_eq!(sizes(Panel::Bottom, Side::Down, Panel::Bottom), (0, -2));
        assert_eq!(sizes(Panel::Chat, Side::Down, Panel::Bottom), (0, 0));
    }

    #[test]
    fn a_dragged_splitter_is_where_the_pointer_left_it() {
        let mut window = window();
        let layout = lay_out(&window, 260, Panel::Editor);
        layout.drag(Panel::Lead, 60, 10, &mut window);
        layout.drag(Panel::Right, 199, 10, &mut window);
        layout.drag(Panel::Bottom, 100, 28, &mut window);
        let layout = lay_out(&window, 260, Panel::Editor);
        assert_eq!(layout.splitters.iter().map(|(splitter, area)| (*splitter, area.x, area.y)).filter(|(splitter, ..)| *splitter != Panel::Projects && *splitter != Panel::Chat).collect::<Vec<_>>(), [(Panel::Lead, 60, 1), (Panel::Bottom, layout.area(Panel::Editor).unwrap().x, 28), (Panel::Right, 199, 1)]);
    }
}
