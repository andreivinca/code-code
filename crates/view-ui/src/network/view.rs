//! The graph as it shows: circles the user moves with a mouse or a finger, a machine's projects
//! with it, and what a click on a parent offers.

mod panel;

use code_code_core::plugin::remote::{Caller, CallerChange};
use code_code_touch_kit::palette_box;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::NetworkSource;
use super::graph::{Graph, LinkState, Machine, Project};
use super::layout::Layout;
use crate::{Pointer, colors};

/// How large the circles are.
const MACHINE_RADIUS: Pixels = px(28.);
const PROJECT_RADIUS: Pixels = px(8.);

/// How far the ring around a parent is from its circle.
const HALO: Pixels = px(6.);

/// How large the sign on a blocked connection is.
const SIGN_RADIUS: Pixels = px(11.);

/// How long the arrow of a connection is, and how far its corners are from the line.
const ARROW_LENGTH: Pixels = px(12.);
const ARROW_SIDE: Pixels = px(5.5);

/// The gap between the sign of a blocked connection and its arrow, and between two arrows.
const ARROW_GAP: Pixels = px(3.);

/// The gap between a circle and its label.
const LABEL_GAP: Pixels = px(5.);

/// The most room the name of a project takes, and its height.
const PROJECT_LABEL: Size<Pixels> = size(px(220.), px(18.));

/// How far to the side of its machine a project is before its name goes beside it rather than
/// below it.
const ASIDE: Pixels = px(45.);

/// The most room those kept out take; more of them scroll.
const BLOCKED_HEIGHT: Pixels = px(140.);

const MENU_WIDTH: Pixels = px(250.);
/// The height of an item of the menu, about: the menu stays clear of the graph's bottom by it.
const MENU_ITEM_HEIGHT: Pixels = px(56.);

/// The border of a machine, and of a parent.
const MACHINE: u32 = 0x8a8a92;
const PARENT: u32 = 0x6fb3f2;
/// A parent's circle, and it under the pointer.
const PARENT_FILL: u32 = 0x24486b;
const PARENT_HOVER: u32 = 0x2f5c88;
/// What a parent's label says it is.
const PARENT_TEXT: u32 = 0x8cc4f7;
/// A test machine's circle, and it under the pointer.
const TEST_MACHINE_FILL: u32 = 0x22452a;
const TEST_MACHINE_HOVER: u32 = 0x2c5a37;
/// What a test machine's label says it is.
const TEST_MACHINE_TEXT: u32 = 0x86d08f;
/// The lines between machines, and from a machine to its projects.
const LINK: u32 = 0x77777f;
const PROJECT_LINK: u32 = 0x55555c;
/// A project under the pointer.
const PROJECT_HOVER: u32 = 0xf0cf98;
/// How much of its color what belongs to a machine that is not connected keeps.
const NOT_CONNECTED: f32 = 0.4;
/// What keeps a parent out, and why something could not be done.
const DANGER: u32 = 0xf0705f;

/// The network that `source` knows, while it shows. Whoever shows it has it drawn again when
/// the network changes.
pub struct NetworkGraph<S> {
    source: S,
    pointer: Pointer,
    /// The room it was last drawn in; `None` before the first time.
    room: Option<Size<Pixels>>,
    held: Option<Held>,
    /// The key of the machine whose menu shows.
    menu: Option<String>,
    /// Why what the user last asked for could not be done.
    error: Option<String>,
    scroll: ScrollHandle,
}

/// A circle the user can take hold of, as it is drawn.
#[derive(Clone)]
struct Grip {
    /// The key of the machine or project it stands for.
    key: String,
    /// Where the machine of a project is, which its place is measured from; `None` for a
    /// machine, whose place is measured from the graph's corner.
    machine: Option<Point<Pixels>>,
    center: Point<Pixels>,
    radius: Pixels,
}

/// The circle the pointer holds.
struct Held {
    grip: Grip,
    /// Where in the graph the pointer took hold of it.
    from: Point<Pixels>,
    /// Its place now, from its origin.
    place: Point<Pixels>,
    /// Whether it moved: a press that does not is a click.
    moved: bool,
    /// The other machines, when it is one: they are kept where they are with it, so that none
    /// comes under it once a machine joins or leaves the graph.
    others: Vec<Grip>,
}

impl Grip {
    /// Where it is from what its place is measured from.
    fn place(&self) -> Point<Pixels> {
        self.center - self.machine.unwrap_or_default()
    }
}

/// A line of the graph.
struct Line {
    ends: (Point<Pixels>, Point<Pixels>),
    width: Pixels,
    color: Hsla,
    dashed: bool,
    /// The arrows on it, each by its corners: who connects to whom.
    arrows: Vec<[Point<Pixels>; 3]>,
}

/// What of a graph is drawn, each in front of the one before it.
#[derive(Default)]
struct Drawing {
    lines: Vec<Line>,
    /// The signs on the lines that are blocked.
    signs: Vec<AnyElement>,
    projects: Vec<AnyElement>,
    machines: Vec<AnyElement>,
    /// The circles in the order they are drawn in.
    grips: Vec<Grip>,
}

impl<S: NetworkSource> NetworkGraph<S> {
    pub fn new(source: S, pointer: Pointer) -> Self {
        Self { source, pointer, room: None, held: None, menu: None, error: None, scroll: ScrollHandle::new() }
    }

    /// How far a press may move and still be a click.
    fn slop(&self) -> Pixels {
        match self.pointer {
            Pointer::Mouse => px(4.),
            Pointer::Finger => px(8.),
        }
    }

    /// How far around a circle a press still takes hold of it.
    fn reach(&self) -> Pixels {
        match self.pointer {
            Pointer::Mouse => px(0.),
            Pointer::Finger => px(12.),
        }
    }

    /// Where the circle `key` is: where the pointer has it, else where the user put it, else
    /// at `default`; always whole in a graph as large as `area`. A project's is from its `machine`.
    fn grip(&self, key: &str, machine: Option<Point<Pixels>>, default: Point<Pixels>, radius: Pixels, area: Size<Pixels>, cx: &App) -> Grip {
        let held = self.held.as_ref().filter(|held| held.grip.key == key).map(|held| held.place);
        let place = held.or_else(|| self.source.place(key, cx)).unwrap_or(default);
        Grip { key: key.to_string(), machine, center: inside(machine.unwrap_or_default() + place, radius, area), radius }
    }

    /// The pointer went down at `at`: take hold of the circle there, the one in front first.
    /// Whether there is one.
    fn press(&mut self, grips: &[Grip], at: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        self.menu = None;
        let reach = self.reach();
        let under = grips.iter().rev().find(|grip| (at - grip.center).magnitude() <= f64::from(grip.radius + reach));
        self.held = under.map(|grip| {
            let others = grips.iter().filter(|other| grip.machine.is_none() && other.machine.is_none() && other.key != grip.key);
            Held { grip: grip.clone(), from: at, place: grip.place(), moved: false, others: others.cloned().collect() }
        });
        cx.notify();
        self.held.is_some()
    }

    /// The pointer that went down is at `at`: move the circle it holds.
    fn drag(&mut self, at: Point<Pixels>, area: Size<Pixels>, cx: &mut Context<Self>) {
        let slop = self.slop();
        let Some(held) = &mut self.held else {
            return;
        };
        let way = at - held.from;
        held.moved |= way.magnitude() >= f64::from(slop);
        if held.moved {
            held.place = inside(held.grip.center + way, held.grip.radius, area) - held.grip.machine.unwrap_or_default();
            cx.notify();
        }
    }

    /// The pointer came up: remember where the circles are now; a click on a parent opens its menu.
    fn release(&mut self, cx: &mut Context<Self>) {
        let Some(held) = self.held.take() else {
            return;
        };
        match held.moved {
            true => {
                let others = held.others.into_iter().map(|other| (other.key.clone(), other.place()));
                self.source.keep_places(others.chain([(held.grip.key, held.place)]).collect(), cx);
            }
            false => self.menu = Some(held.grip.key),
        }
        cx.notify();
    }

    /// Have `machine` do what `change` says; the graph says why it could not be done.
    fn change(&mut self, machine: &str, change: CallerChange, cx: &mut Context<Self>) {
        self.menu = None;
        self.error = None;
        let changing = self.source.change(machine, change, cx);
        cx.spawn(async move |this, cx| {
            let changed = changing.await;
            let _ = this.update(cx, |this, cx| {
                this.error = changed.err().map(|error| format!("{error:#}"));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The circles of `graph` laid out as `layout`, and the lines between them.
    fn draw(&self, graph: &Graph, layout: &Layout, cx: &App) -> Drawing {
        let area = layout.size;
        let machines: Vec<Grip> = graph.machines.iter().zip(&layout.machines).map(|(machine, default)| self.grip(&machine.key, None, *default, MACHINE_RADIUS, area, cx)).collect();
        let mut drawing = Drawing::default();
        for (index, link) in graph.links.iter().enumerate() {
            let ends = (machines[link.ends.0].center, machines[link.ends.1].center);
            let color = match link.state {
                LinkState::Connected => rgb(LINK).into(),
                LinkState::NotConnected => self.shade(rgb(LINK), false, cx),
                LinkState::Blocked => rgb(DANGER).into(),
            };
            let arrows = arrows(ends, link.both_ways, link.state == LinkState::Blocked);
            drawing.lines.push(Line { ends, width: px(1.6), color, dashed: link.state != LinkState::Connected, arrows });
            if link.state == LinkState::Blocked {
                drawing.signs.push(self.render_blocked_sign(index, ends, cx));
            }
        }
        for ((machine, grip), offsets) in graph.machines.iter().zip(&machines).zip(&layout.projects) {
            for (project, offset) in machine.projects.iter().zip(offsets) {
                let beside = self.grip(&project.key, Some(grip.center), *offset, PROJECT_RADIUS, area, cx);
                drawing.lines.push(Line { ends: (grip.center, beside.center), width: px(1.1), color: self.shade(rgb(PROJECT_LINK), machine.connected, cx), dashed: false, arrows: Vec::new() });
                drawing.projects.extend(self.render_project(project, machine.connected, &beside, area, cx));
                drawing.grips.push(beside);
            }
        }
        for (index, (machine, grip)) in graph.machines.iter().zip(&machines).enumerate() {
            drawing.machines.extend(self.render_machine(machine, index == 0, grip, layout, cx));
        }
        drawing.grips.extend(machines);
        drawing
    }

    fn render_machine(&self, machine: &Machine, here: bool, grip: &Grip, layout: &Layout, cx: &App) -> Vec<AnyElement> {
        let (center, parent) = (grip.center, machine.is_parent());
        let (border, width) = match (here, parent) {
            (true, _) => (colors::ACCENT, px(2.6)),
            (_, true) => (PARENT, px(3.)),
            _ if machine.test_machine => (colors::TEST_MACHINE, px(2.6)),
            _ => (MACHINE, px(1.8)),
        };
        let (fill, hover): (Hsla, Hsla) = match (machine.test_machine, parent) {
            (true, _) => (rgb(TEST_MACHINE_FILL).into(), rgb(TEST_MACHINE_HOVER).into()),
            (_, true) => (rgb(PARENT_FILL).into(), rgb(PARENT_HOVER).into()),
            _ => (cx.theme().background, cx.theme().list_active),
        };
        let halo = parent.then(|| circle(center, MACHINE_RADIUS + HALO).border(px(1.5)).border_color(Hsla::from(rgb(PARENT)).opacity(0.5)).into_any_element());
        let body = self
            .render_circle(format!("network-machine-{}", machine.key), grip)
            .flex()
            .items_center()
            .justify_center()
            .border(width)
            .border_color(self.shade(rgb(border), machine.connected, cx))
            .text_color(self.shade(cx.theme().foreground, machine.connected, cx))
            .when(!machine.connected, |circle| circle.border_dashed())
            .bg(fill)
            .hover(|circle| circle.bg(hover))
            .child(Icon::new(machine_icon(machine, here)).with_size(px(22.)))
            .role(Role::Button)
            .aria_label(machine.label.clone())
            .test_support()
            .into_any_element();
        let room = (center.x.min(layout.size.width - center.x) * 2.).min(layout.label_width);
        let above = MACHINE_RADIUS + LABEL_GAP + if parent { HALO } else { px(0.) };
        let label = self.machine_label(machine, here, cx).absolute().w(room).left(center.x - room / 2.).bottom(layout.size.height - center.y + above).into_any_element();
        halo.into_iter().chain([body, label]).collect()
    }

    /// The circle of `project` and its name; `connected` when its machine is.
    fn render_project(&self, project: &Project, connected: bool, grip: &Grip, area: Size<Pixels>, cx: &App) -> [AnyElement; 2] {
        let body = self
            .render_circle(format!("network-project-{}", project.key), grip)
            .bg(self.shade(rgb(colors::FOLDER), connected, cx))
            .hover(|circle| circle.bg(self.shade(rgb(PROJECT_HOVER), connected, cx)))
            .test_support()
            .into_any_element();
        let (center, way, gap) = (grip.center, grip.place(), PROJECT_RADIUS + LABEL_GAP);
        let label = h_flex().absolute().h(PROJECT_LABEL.height).text_xs().text_color(self.shade(rgb(colors::FILE), connected, cx));
        let (top, width) = (center.y - PROJECT_LABEL.height / 2., PROJECT_LABEL.width);
        let label = if way.x.abs() < ASIDE {
            let below = match way.y >= px(0.) {
                true => center.y + gap,
                false => center.y - gap - PROJECT_LABEL.height,
            };
            label.w(width).left(center.x - width / 2.).top(below).justify_center()
        } else if way.x > px(0.) {
            label.w(width.min(area.width - center.x - gap)).left(center.x + gap).top(top)
        } else {
            let width = width.min(center.x - gap);
            label.w(width).left(center.x - gap - width).top(top).justify_end()
        };
        [body, label.child(self.over_lines(project.name.clone(), cx)).into_any_element()]
    }

    /// The sign in the middle of the `index`th link, from one of its `ends` to the other, that
    /// says that this connection is what is blocked.
    fn render_blocked_sign(&self, index: usize, ends: (Point<Pixels>, Point<Pixels>), cx: &App) -> AnyElement {
        circle(point((ends.0.x + ends.1.x) / 2., (ends.0.y + ends.1.y) / 2.), SIGN_RADIUS)
            .id(("network-blocked-link", index))
            .flex()
            .items_center()
            .justify_center()
            .bg(self.ground(cx))
            .text_color(rgb(DANGER))
            .child(Icon::new(IconName::Ban).small())
            .test_support()
            .into_any_element()
    }

    /// What is written above `machine`: its name, and what it is to the one the window is on.
    fn machine_label(&self, machine: &Machine, here: bool, cx: &App) -> Div {
        let (role, color) = match (here, machine.is_parent(), machine.connected) {
            (true, ..) if machine.is_phone() => (Some("this phone"), cx.theme().muted_foreground),
            (true, ..) => (Some("this machine"), cx.theme().muted_foreground),
            (_, true, _) => (Some("parent"), rgb(PARENT_TEXT).into()),
            _ if !machine.blocked_by.is_empty() => (Some("connection blocked"), rgb(DANGER).into()),
            (.., false) => (Some("not connected"), cx.theme().muted_foreground),
            _ if machine.test_machine => (Some("test machine"), rgb(TEST_MACHINE_TEXT).into()),
            _ => (None, cx.theme().muted_foreground),
        };
        v_flex()
            .items_center()
            .child(self.over_lines(machine.label.clone(), cx).text_color(self.shade(cx.theme().accent_foreground, machine.connected, cx)).font_weight(FontWeight::SEMIBOLD))
            .children(role.map(|role| self.over_lines(role.to_string(), cx).text_xs().text_color(self.shade(color, machine.connected, cx))))
    }

    /// `text` of a label, which the lines under it do not cross.
    fn over_lines(&self, text: String, cx: &App) -> Div {
        div().max_w_full().px_1().rounded_sm().truncate().bg(self.ground(cx).opacity(0.8)).child(text)
    }

    /// What the graph is drawn on: the desktop's popup or the phone's screen.
    fn ground(&self, cx: &App) -> Hsla {
        match self.pointer {
            Pointer::Mouse => cx.theme().popover,
            Pointer::Finger => cx.theme().background,
        }
    }

    /// The `color` of what belongs to a machine: nearer to the ground unless it is `connected`,
    /// and still opaque, for the lines under it.
    fn shade(&self, color: impl Into<Hsla>, connected: bool, cx: &App) -> Hsla {
        match connected {
            true => color.into(),
            false => self.ground(cx).blend(color.into().opacity(NOT_CONNECTED)),
        }
    }

    /// The circle `id`, which shows that it can be moved.
    fn render_circle(&self, id: String, grip: &Grip) -> Stateful<Div> {
        let held = self.held.as_ref().is_some_and(|held| held.grip.key == grip.key);
        circle(grip.center, grip.radius).id(SharedString::from(id)).map(|circle| match held {
            true => circle.cursor_grabbing(),
            false => circle.cursor_grab(),
        })
    }

    /// The menu that is open, in a graph as large as `area`: what there is to do about a
    /// parent, or about one whose connection is blocked, for each machine it connects to.
    fn render_menu(&self, graph: &Graph, drawing: &Drawing, area: Size<Pixels>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let key = self.menu.as_ref()?;
        let parent = graph.machines.iter().find(|machine| machine.key == *key)?;
        let caller = parent.caller.as_ref().filter(|caller| !caller.key().is_empty())?;
        let center = drawing.grips.iter().find(|grip| grip.key == *key)?.center;
        let mut items: Vec<_> = parent.parent_of.iter().flat_map(|&index| self.menu_items(caller, &graph.machines[index], index, cx)).collect();
        items.extend(parent.blocked_by.iter().map(|&index| self.unblock_item(caller, &graph.machines[index], index, cx)));
        if items.is_empty() {
            return None;
        }
        let (right, height) = (center.x + MACHINE_RADIUS + HALO * 2., MENU_ITEM_HEIGHT * items.len() as f32);
        let menu = palette_box(v_flex().id("network-menu").occlude(), cx)
            .absolute()
            .left(right.min(area.width - MENU_WIDTH).max(px(0.)))
            .top((center.y - MACHINE_RADIUS).min(area.height - height).max(px(0.)))
            .w(MENU_WIDTH)
            .children(items)
            .test_support();
        Some(menu.into_any_element())
    }

    /// What there is to do about `caller`, a parent of `machine`, which is at `index`.
    fn menu_items(&self, caller: &Caller, machine: &Machine, index: usize, cx: &mut Context<Self>) -> [AnyElement; 2] {
        let (key, name) = (caller.key().to_string(), machine.key.clone());
        let (remove, block, from) = match index {
            0 => ("Remove".to_string(), "Block connection".to_string(), "this machine".to_string()),
            _ => (format!("Remove from {}", machine.label), format!("Block connection to {}", machine.label), machine.label.clone()),
        };
        let removable = caller.identity.is_some();
        let (removes, blocks) = (removal(caller, &from), blocking(&from));
        let (removed, from) = (key.clone(), name.clone());
        [
            menu_item(("network-remove", index), IconName::Unplug, remove, removes, cx)
                .map(|item| match removable {
                    true => item.on_click(cx.listener(move |this, _, _, cx| this.change(&from, CallerChange::Remove(removed.clone()), cx))),
                    false => item.opacity(0.6),
                })
                .test_support()
                .into_any_element(),
            menu_item(("network-block", index), IconName::Ban, block, blocks, cx)
                .text_color(rgb(DANGER))
                .on_click(cx.listener(move |this, _, _, cx| this.change(&name, CallerChange::Block(key.clone()), cx)))
                .test_support()
                .into_any_element(),
        ]
    }

    /// What lets `caller` connect again to `machine`, which is at `index` and blocks it.
    fn unblock_item(&self, caller: &Caller, machine: &Machine, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let (key, name) = (caller.key().to_string(), machine.key.clone());
        let (unblock, to) = match index {
            0 => ("Unblock connection".to_string(), "this machine"),
            _ => (format!("Unblock connection to {}", machine.label), machine.label.as_str()),
        };
        menu_item(("network-menu-unblock", index), IconName::Link, unblock, format!("It can connect to {to} again."), cx)
            .on_click(cx.listener(move |this, _, _, cx| this.change(&name, CallerChange::Unblock(key.clone()), cx)))
            .test_support()
            .into_any_element()
    }

    /// The connections that are blocked, each with what allows it again, below the graph; `None` without any.
    fn render_blocked(&self, graph: &Graph, cx: &mut Context<Self>) -> Option<impl IntoElement + use<S>> {
        let rows: Vec<_> = graph
            .blocked
            .iter()
            .enumerate()
            .map(|(row, (index, caller))| {
                let (machine, key) = (graph.machines[*index].key.clone(), caller.key().to_string());
                let text = format!("Blocked: {} to {}", caller.computer, graph.machines[*index].label);
                let unblock = Button::new(("network-unblock", row)).secondary().small().label("Unblock");
                h_flex()
                    .flex_none()
                    .px_4()
                    .py_1()
                    .gap_2()
                    .child(div().flex_1().min_w_0().truncate().text_color(cx.theme().muted_foreground).child(text))
                    .child(self.pointer.sized(unblock).on_click(cx.listener(move |this, _, _, cx| this.change(&machine, CallerChange::Unblock(key.clone()), cx))))
            })
            .collect();
        (!rows.is_empty()).then(|| v_flex().id("network-blocked").flex_none().max_h(BLOCKED_HEIGHT).py_1().border_t_1().border_color(cx.theme().border).overflow_y_scroll().children(rows).test_support())
    }

    /// What tells the graph how much room it has: it is laid out in that from the next frame on.
    fn measure(&self, cx: &mut Context<Self>) -> impl IntoElement + use<S> {
        let graph = cx.weak_entity();
        canvas(
            move |bounds, window, cx| {
                window.defer(cx, move |_, cx| {
                    let _ = graph.update(cx, |this, cx| {
                        if this.room != Some(bounds.size) {
                            this.room = Some(bounds.size);
                            cx.notify();
                        }
                    });
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }

    /// The whole graph, in the room it has.
    fn render_graph(&self, graph: &Graph, room: Size<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let layout = Layout::of(graph, room);
        let mut drawing = self.draw(graph, &layout, cx);
        let menu = self.render_menu(graph, &drawing, layout.size, cx);
        let surface = surface(cx.weak_entity(), std::mem::take(&mut drawing.lines), std::mem::take(&mut drawing.grips), layout.size);
        let content = div().relative().w_full().h(layout.size.height).child(surface).children(drawing.signs).children(drawing.projects).children(drawing.machines).children(menu);
        div().id("network-scroll").size_full().overflow_y_scroll().track_scroll(&self.scroll).child(content).into_any_element()
    }
}

impl<S: NetworkSource> Render for NetworkGraph<S> {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let graph = Graph::of(self.source.network(cx));
        let shown = self.room.map(|room| self.render_graph(&graph, room, cx));
        let error = self.error.clone().map(|error| div().flex_none().px_4().py_2().text_color(rgb(DANGER)).child(error));
        let drawn = v_flex().flex_1().min_w_0().h_full().child(div().relative().flex_1().min_h_0().overflow_hidden().child(self.measure(cx)).children(shown)).children(error);
        match self.pointer {
            Pointer::Mouse => h_flex().size_full().child(self.render_panel(&graph, cx)).child(drawn),
            Pointer::Finger => h_flex().size_full().child(drawn.children(self.render_blocked(&graph, cx))),
        }
    }
}

impl Line {
    /// Paint it in a graph whose corner is at `corner` of the window.
    fn paint(&self, corner: Point<Pixels>, window: &mut Window) {
        let mut path = PathBuilder::stroke(self.width);
        if self.dashed {
            path = path.dash_array(&[px(5.), px(5.)]);
        }
        path.move_to(corner + self.ends.0);
        path.line_to(corner + self.ends.1);
        if let Ok(path) = path.build() {
            window.paint_path(path, self.color);
        }
        for arrow in &self.arrows {
            let mut path = PathBuilder::fill();
            path.add_polygon(&arrow.map(|corner_of_arrow| corner + corner_of_arrow), true);
            if let Ok(path) = path.build() {
                window.paint_path(path, self.color);
            }
        }
    }
}

/// The arrows in the middle of the line from one of its `ends` to the other, each by its tip and
/// its two other corners: one towards the second end, and one back when it goes `both_ways`. They
/// leave room for the sign between them when the line has one (`signed`).
fn arrows(ends: (Point<Pixels>, Point<Pixels>), both_ways: bool, signed: bool) -> Vec<[Point<Pixels>; 3]> {
    let (from, to) = ends;
    let way = to - from;
    let length = way.magnitude() as f32;
    if length == 0. {
        return Vec::new();
    }
    let (along, across) = (point(way.x / length, way.y / length), point(-way.y / length, way.x / length));
    let middle = point((from.x + to.x) / 2., (from.y + to.y) / 2.);
    let base = match (signed, both_ways) {
        (true, _) => SIGN_RADIUS + ARROW_GAP,
        (false, true) => ARROW_GAP / 2.,
        (false, false) => -ARROW_LENGTH / 2.,
    };
    let arrow = |side: f32| {
        let at = |out: Pixels, aside: Pixels| middle + along * (f32::from(out) * side) + across * f32::from(aside);
        [at(base + ARROW_LENGTH, px(0.)), at(base, ARROW_SIDE), at(base, -ARROW_SIDE)]
    };
    match both_ways {
        true => vec![arrow(1.), arrow(-1.)],
        false => vec![arrow(1.)],
    }
}

/// What is under the circles of `graph`, as large as `area`: its `lines`, and what has the
/// pointer take hold of one of its `grips` and move it anywhere in the window.
fn surface<S: NetworkSource>(graph: WeakEntity<NetworkGraph<S>>, lines: Vec<Line>, grips: Vec<Grip>, area: Size<Pixels>) -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, _| {
            for line in lines {
                line.paint(bounds.origin, window);
            }
            on_finger(graph.clone(), grips.clone(), bounds.origin, area, hitbox.clone(), window);
            on_mouse(graph, grips, bounds.origin, area, hitbox, window);
        },
    )
    .absolute()
    .size_full()
}

fn on_finger<S: NetworkSource>(graph: WeakEntity<NetworkGraph<S>>, grips: Vec<Grip>, corner: Point<Pixels>, area: Size<Pixels>, hitbox: Hitbox, window: &mut Window) {
    window.on_mouse_event(move |event: &TouchDragEvent, phase, window, cx| {
        if !phase.bubble() {
            return;
        }
        let _ = graph.update(cx, |this, cx| match event.phase {
            TouchPhase::Started => {
                let free = !window.default_prevented() && hitbox.is_hovered(window);
                if free && this.press(&grips, event.start_position - corner, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }
            TouchPhase::Moved => this.drag(event.position - corner, area, cx),
            TouchPhase::Ended | TouchPhase::Cancelled => this.release(cx),
        });
    });
}

fn on_mouse<S: NetworkSource>(graph: WeakEntity<NetworkGraph<S>>, grips: Vec<Grip>, corner: Point<Pixels>, area: Size<Pixels>, hitbox: Hitbox, window: &mut Window) {
    let (moved, released) = (graph.clone(), graph.clone());
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if phase.bubble() && event.button == MouseButton::Left && hitbox.is_hovered(window) {
            let _ = graph.update(cx, |this, cx| this.press(&grips, event.position - corner, cx));
        }
    });
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
        if phase.bubble() && event.pressed_button == Some(MouseButton::Left) {
            let _ = moved.update(cx, |this, cx| this.drag(event.position - corner, area, cx));
        }
    });
    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
        if phase.bubble() && event.button == MouseButton::Left {
            let _ = released.update(cx, |this, cx| this.release(cx));
        }
    });
}

/// `center`, moved as little as it takes for a circle of `radius` there to be whole in `area`.
fn inside(center: Point<Pixels>, radius: Pixels, area: Size<Pixels>) -> Point<Pixels> {
    let within = |at: Pixels, room: Pixels| at.min(room - radius).max(radius);
    point(within(center.x, area.width), within(center.y, area.height))
}

/// A circle of `radius` around `center`.
fn circle(center: Point<Pixels>, radius: Pixels) -> Div {
    div().absolute().left(center.x - radius).top(center.y - radius).size(radius * 2.).rounded_full()
}

/// The icon of `machine`, which the window is on when it is `here`.
fn machine_icon(machine: &Machine, here: bool) -> IconName {
    match machine.added_by {
        _ if machine.test_machine => IconName::FlaskConical,
        _ if machine.is_phone() => IconName::Smartphone,
        None if !here => IconName::Monitor,
        _ => IconName::Server,
    }
}

/// What comes of having the parent `caller` take the machine called `from` out of its list.
fn removal(caller: &Caller, from: &str) -> String {
    match caller.identity {
        Some(_) => format!("It drops {from} from its list. It can add it again."),
        None => "Its code-code is too old for this: update it there, or block it.".to_string(),
    }
}

/// What comes of blocking the connection of a parent to the machine called `to`.
fn blocking(to: &str) -> String {
    format!("It can't connect to {to} until you unblock it. Its other connections stay.")
}

/// An item of a parent's menu: what it does, and under it what comes of it.
fn menu_item(id: impl Into<ElementId>, icon: IconName, title: String, description: String, cx: &App) -> Stateful<Div> {
    h_flex()
        .id(id)
        .role(Role::MenuItem)
        .aria_label(title.clone())
        .items_start()
        .gap_2()
        .px_2()
        .py_1p5()
        .rounded_sm()
        .cursor_pointer()
        .hover(|item| item.bg(cx.theme().list_hover))
        .child(Icon::new(icon).small().mt_1().flex_none())
        .child(v_flex().flex_1().min_w_0().child(div().truncate().child(title)).child(div().text_xs().whitespace_normal().text_color(cx.theme().muted_foreground).child(description)))
}
