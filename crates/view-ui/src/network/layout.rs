//! Where the graph puts its circles until the user moves them. In a wide room from left to
//! right: the parents, the machine the window is on, then the machines each added, the projects
//! below their machine. In a narrow one from top to bottom, the projects beside their machine.

use gpui_kit::{Pixels, Point, Size, point, px};

use super::graph::{Graph, Machine};

/// The least width of a wide room.
const WIDE: Pixels = px(700.);

/// How far below the top of its own room a machine's circle is: its name is above it.
const ABOVE: Pixels = px(75.);
/// The room of a machine without projects, from top to bottom.
const ALONE: Pixels = px(130.);

/// In a wide room, how far the circles at the sides stay from its edges, and the most room
/// between two columns of machines.
const MARGIN: Pixels = px(130.);
const COLUMN_GAP: Pixels = px(310.);

/// In a wide room, how far the projects are from their machine: every second one farther, when
/// there are many.
const NEAR: Pixels = px(115.);
const FAR: Pixels = px(165.);
/// The most projects that are all near their machine.
const ALL_NEAR: usize = 3;
/// The room below the lowest project.
const BELOW: Pixels = px(30.);

/// In a narrow room, the least width of a parent, where the circles of the machines start, and
/// how much further right those of the machines they added are, this many times at most.
const PARENT_WIDTH: Pixels = px(125.);
const INDENT: Pixels = px(72.);
const INDENT_STEP: Pixels = px(20.);
const MOST_STEPS: usize = 2;
/// In a narrow room, where the circles of the projects are, and the height of each.
const PROJECTS_LEFT: Pixels = px(185.);
const PROJECT_HEIGHT: Pixels = px(28.);

/// The most room the name of a machine takes, in a wide room and in a narrow one.
const WIDE_LABEL: Pixels = px(220.);
const NARROW_LABEL: Pixels = px(125.);

/// Where the circles of a graph are.
pub(super) struct Layout {
    /// The centers of the machines.
    pub machines: Vec<Point<Pixels>>,
    /// Where the projects of each machine are from its center.
    pub projects: Vec<Vec<Point<Pixels>>>,
    /// How large the graph is: higher than its room when that is narrow and it needs more.
    pub size: Size<Pixels>,
    /// The most room the name of a machine takes.
    pub label_width: Pixels,
}

impl Layout {
    /// The layout of `graph` in `room`.
    pub fn of(graph: &Graph, room: Size<Pixels>) -> Self {
        match room.width >= WIDE {
            true => wide(graph, room),
            false => narrow(graph, room),
        }
    }
}

/// The parents of `graph` that are not listed, by index.
fn unlisted(graph: &Graph) -> Vec<usize> {
    (1..graph.machines.len()).filter(|&index| graph.machines[index].added_by.is_none()).collect()
}

/// The machines the one at `index` added, by index.
fn added(graph: &Graph, index: usize) -> Vec<usize> {
    (0..graph.machines.len()).filter(|&other| graph.machines[other].added_by == Some(index)).collect()
}

fn wide(graph: &Graph, room: Size<Pixels>) -> Layout {
    let parents = unlisted(graph);
    let mut columns = vec![0; graph.machines.len()];
    columns[0] = usize::from(!parents.is_empty());
    for (index, machine) in graph.machines.iter().enumerate() {
        if let Some(adder) = machine.added_by {
            columns[index] = columns[adder] + 1;
        }
    }
    let last = columns.iter().copied().max().unwrap_or_default();
    let gap = match last {
        0 => px(0.),
        gaps => ((room.width - MARGIN * 2.) / gaps as f32).min(COLUMN_GAP),
    };
    let left = (room.width - gap * last as f32) / 2.;

    let mut rows = Rows { graph, tops: vec![px(0.); graph.machines.len()] };
    let (tree, beside) = (rows.place(0, px(0.)), rows.stack(&parents, px(0.)));
    let center = |index: usize| {
        let height = match parents.contains(&index) {
            true => beside,
            false => tree,
        };
        let scale = (room.height / height).min(1.);
        let top = (room.height - height * scale) / 2.;
        point(left + gap * columns[index] as f32, top + (rows.tops[index] + ABOVE) * scale)
    };
    let machines = (0..graph.machines.len()).map(center).collect();
    let projects = graph.machines.iter().map(|machine| on_arc(machine.projects.len())).collect();
    Layout { machines, projects, size: room, label_width: WIDE_LABEL }
}

/// The machines of a graph from top to bottom, each beside those it added.
struct Rows<'a> {
    graph: &'a Graph,
    /// Where the room of each machine starts.
    tops: Vec<Pixels>,
}

impl Rows<'_> {
    /// Place the machine at `index` and those it added from `top` down: how much room they take.
    fn place(&mut self, index: usize, top: Pixels) -> Pixels {
        let own = match self.graph.machines[index].projects.len() {
            0 => ALONE,
            count if count <= ALL_NEAR => ABOVE + NEAR + BELOW,
            _ => ABOVE + FAR + BELOW,
        };
        let height = self.stack(&added(self.graph, index), top).max(own);
        self.tops[index] = top + (height - own) / 2.;
        height
    }

    /// Place the machines at `indexes`, each with those it added, one below the other.
    fn stack(&mut self, indexes: &[usize], top: Pixels) -> Pixels {
        indexes.iter().fold(px(0.), |height, &index| height + self.place(index, top + height))
    }
}

/// Where `count` projects are from the center of their machine: on an arc below it, from left
/// to right.
fn on_arc(count: usize) -> Vec<Point<Pixels>> {
    let gaps = count.saturating_sub(1) as f32;
    let arc = match count {
        0..=ALL_NEAR => gaps * 60.,
        _ => (gaps * 14.).clamp(120., 280.),
    };
    let step = match count {
        0 | 1 => 0.,
        _ => arc / gaps,
    };
    (0..count)
        .map(|index| {
            let angle = (90. + arc / 2. - index as f32 * step).to_radians();
            let radius = match count > ALL_NEAR && index % 2 == 1 {
                true => FAR,
                false => NEAR,
            };
            point(radius * angle.cos(), radius * angle.sin())
        })
        .collect()
}

/// The machines without projects that come first are side by side at the top: the parents, and
/// the one the window is on, which on a phone has none.
fn narrow(graph: &Graph, room: Size<Pixels>) -> Layout {
    let mut machines = vec![Point::default(); graph.machines.len()];
    let (mut first, mut listed) = (unlisted(graph), Vec::new());
    match graph.machines[0].projects.is_empty() {
        true => first.push(0),
        false => listed.push((0, 0)),
    }
    listed.extend(below(graph, 0, listed.len()));
    let in_row = ((room.width / PARENT_WIDTH) as usize).max(1);
    let mut top = px(0.);
    for row in first.chunks(in_row) {
        for (column, &index) in row.iter().enumerate() {
            machines[index] = point(room.width * (column as f32 + 0.5) / row.len() as f32, top + ABOVE);
        }
        top += ALONE;
    }
    for (index, steps) in listed {
        let half = list_height(&graph.machines[index]) / 2.;
        let center = top + ABOVE.max(half);
        machines[index] = point(INDENT + INDENT_STEP * steps.min(MOST_STEPS) as f32, center);
        top = center + (ALONE - ABOVE).max(half);
    }
    let projects = graph.machines.iter().zip(&machines).map(|(machine, center)| in_list(machine, *center)).collect();
    Layout { machines, projects, size: Size { width: room.width, height: room.height.max(top) }, label_width: NARROW_LABEL }
}

/// The machines the one at `index` added, `steps` further right than the leftmost ones, each
/// followed by those it added itself, with how many steps further right it is.
fn below(graph: &Graph, index: usize, steps: usize) -> Vec<(usize, usize)> {
    added(graph, index).into_iter().flat_map(|added| std::iter::once((added, steps)).chain(below(graph, added, steps + 1))).collect()
}

/// The height of the projects of `machine`, one below the other.
fn list_height(machine: &Machine) -> Pixels {
    PROJECT_HEIGHT * machine.projects.len() as f32
}

/// Where the projects of `machine` are from its `center`: one below the other, beside it.
fn in_list(machine: &Machine, center: Point<Pixels>) -> Vec<Point<Pixels>> {
    let first = (PROJECT_HEIGHT - list_height(machine)) / 2.;
    (0..machine.projects.len()).map(|index| point(PROJECTS_LEFT - center.x, first + PROJECT_HEIGHT * index as f32)).collect()
}

#[cfg(test)]
mod tests {
    use gpui_kit::{px, size};

    use super::super::graph::{Graph, Machine, Project};
    use super::{Layout, on_arc};

    fn machine(added_by: Option<usize>, projects: usize) -> Machine {
        let projects = (0..projects).map(|index| Project { key: index.to_string(), name: index.to_string() }).collect();
        Machine { key: String::new(), label: String::new(), caller: None, connected: true, test_machine: false, parent_of: Vec::new(), blocked_by: Vec::new(), added_by, projects }
    }

    fn graph(machines: impl IntoIterator<Item = Machine>) -> Graph {
        Graph { machines: machines.into_iter().collect(), links: Vec::new(), blocked: Vec::new() }
    }

    /// This machine with seven projects, one it added that added another, a second it added,
    /// and two parents.
    fn usual() -> Graph {
        graph([machine(None, 7), machine(Some(0), 2), machine(Some(1), 0), machine(Some(0), 0), machine(None, 0), machine(None, 0)])
    }

    #[test]
    fn in_a_wide_room_the_parents_are_on_the_left_and_what_a_machine_added_right_of_it() {
        let room = size(px(1080.), px(600.));
        let layout = Layout::of(&usual(), room);
        let places = &layout.machines;
        let (here, added, nested, other, parents) = (places[0], places[1], places[2], places[3], &places[4..]);
        assert!(parents.iter().all(|parent| parent.x < here.x) && parents[0].y < parents[1].y);
        assert!(here.x < added.x && added.x < nested.x && other.x == added.x && added.y < other.y);
        assert!(places.iter().all(|place| place.x > px(0.) && place.x < room.width && place.y > px(0.) && place.y < room.height));
        assert_eq!(layout.size, room);
    }

    #[test]
    fn in_a_narrow_room_the_parents_are_at_the_top_and_all_is_one_below_the_other() {
        let room = size(px(390.), px(600.));
        let layout = Layout::of(&usual(), room);
        let places = &layout.machines;
        assert!(places[4].y == places[5].y && places[5].y < places[0].y);
        assert!(places[0].y < places[1].y && places[1].y < places[2].y && places[2].y < places[3].y);
        let all = places.iter().zip(&layout.projects).flat_map(|(place, projects)| projects.iter().map(|project| *place + *project).chain([*place]));
        assert!(all.into_iter().all(|place| place.x > px(0.) && place.x < room.width && place.y > px(0.) && place.y < layout.size.height));
    }

    #[test]
    fn on_a_phone_it_is_beside_the_parents() {
        let places = Layout::of(&graph([machine(None, 0), machine(Some(0), 2), machine(None, 0)]), size(px(360.), px(600.))).machines;
        assert!(places[0].y == places[2].y && places[2].x < places[0].x && places[0].y < places[1].y);
    }

    #[test]
    fn a_crowd_of_machines_fits_a_wide_room_and_makes_a_narrow_one_scroll() {
        let crowd = graph(std::iter::once(machine(None, 0)).chain((0..20).map(|_| machine(Some(0), 4))));
        let apart = |layout: &Layout| layout.machines.windows(2).skip(1).all(|pair| pair[0].y < pair[1].y) && layout.machines.iter().all(|place| place.y < layout.size.height);
        let (wide, narrow) = (Layout::of(&crowd, size(px(1080.), px(600.))), Layout::of(&crowd, size(px(390.), px(600.))));
        assert!(apart(&wide) && apart(&narrow));
        assert!(wide.size.height == px(600.) && narrow.size.height > px(2000.));
    }

    #[test]
    fn projects_are_below_their_machine_and_apart() {
        assert!(on_arc(0).is_empty());
        let one = on_arc(1)[0];
        assert!(one.x.abs() < px(0.1) && one.y > px(100.));
        let many = on_arc(7);
        assert!(many.iter().all(|place| place.y > px(50.)));
        let apart = |index: usize| many[index + 1..].iter().all(|other| (*other - many[index]).magnitude() > 50.);
        assert!((0..many.len()).all(apart));
    }
}
