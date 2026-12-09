//! The Debug panel: the call stack of the paused program and the local
//! variables of the frame chosen in it, expanded on demand. It asks the
//! debugger itself and tells the workspace which frame to show in the editor.
//! It shows one section at a time, chosen with the small tabs at its bottom.
//! The Watch section evaluates the workspace's watch expressions in the chosen
//! frame; adding and removing them goes through the workspace, which keeps them.

use std::rc::Rc;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};
use crate::debugger::{DapClient, StackFrame, Variable, evaluate_variable, frame_variables, variables};
use crate::paths;
use crate::ui::tabs::{self, TabColors};

const ROW_HEIGHT: f32 = 22.;
const INDENT: f32 = 14.;
const SECTION_TAB_HEIGHT: f32 = 24.;

pub enum DebugPanelEvent {
    /// Show where this frame is in the editor.
    ShowFrame(StackFrame),
    /// Watch this expression too.
    AddWatch(String),
    /// Stop watching the expression at this index.
    RemoveWatch(usize),
}

/// The sections of the panel, one shown at a time.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DebugSection {
    CallStack,
    Locals,
    Watch,
}

impl DebugSection {
    const ALL: [Self; 3] = [Self::CallStack, Self::Locals, Self::Watch];

    fn title(self) -> &'static str {
        match self {
            Self::CallStack => "Call Stack",
            Self::Locals => "Locals",
            Self::Watch => "Watch",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::CallStack => "call_stack",
            Self::Locals => "locals",
            Self::Watch => "watch",
        }
    }
}

/// The variable trees of the panel.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tree {
    Locals,
    /// A top row per watch expression, with the members opened under it.
    Watch,
}

/// A variable as a row of the Locals or Watch tree.
struct VariableRow {
    variable: Variable,
    depth: usize,
    expanded: bool,
}

impl VariableRow {
    fn top(variable: Variable) -> Self {
        Self { variable, depth: 0, expanded: false }
    }
}

pub struct DebugPanel {
    /// The debugger of the paused program, while one is paused.
    client: Option<Rc<DapClient>>,
    frames: Vec<StackFrame>,
    selected: Option<usize>,
    variables: Vec<VariableRow>,
    /// The watch expressions, as the workspace keeps them.
    watches: Vec<String>,
    watch_rows: Vec<VariableRow>,
    /// Where a new watch expression is typed.
    watch_input: Entity<InputState>,
    /// Shown when no program is paused.
    message: SharedString,
    /// The section on show.
    section: DebugSection,
    /// Changes with every stop and every frame chosen, so answers that arrive
    /// for an earlier one are dropped.
    generation: usize,
    /// As `generation`, for the Watch tree, which also changes with the expressions.
    watch_generation: usize,
    frames_scroll: UniformListScrollHandle,
    variables_scroll: UniformListScrollHandle,
    watch_scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<DebugPanelEvent> for DebugPanel {}

impl DebugPanel {
    /// The name of the section shown, as MCP tools take it.
    pub fn section_name(&self) -> &'static str {
        self.section.name()
    }

    /// Show the section named `name` (call_stack, locals or watch).
    pub fn select_section(&mut self, name: &str, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let section = DebugSection::ALL
            .into_iter()
            .find(|section| section.name() == name)
            .ok_or_else(|| anyhow::anyhow!("Unknown Debug section '{name}': call_stack, locals or watch"))?;
        self.show_section(section, cx);
        Ok(())
    }

    /// The names of the sections, as MCP tools take them.
    pub fn section_names() -> Vec<&'static str> {
        DebugSection::ALL.iter().map(|section| section.name()).collect()
    }

    /// A snapshot of the currently displayed debugger rows, without issuing debugger requests.
    pub fn snapshot(&self) -> Value {
        let rows = |rows: &[VariableRow]| rows.iter().map(|row| json!({
            "name": row.variable.name, "value": row.variable.value, "type": row.variable.type_name,
            "depth": row.depth, "expanded": row.expanded, "has_children": row.variable.variables_reference != 0,
        })).collect::<Vec<_>>();
        json!({
            "section": self.section.name(),
            "sections": Self::section_names(),
            "message": self.message.to_string(),
            "selected_frame": self.selected,
            "frames": self.frames.iter().enumerate().map(|(ix, frame)| json!({
                "index": ix, "name": frame.name, "path": frame.path(), "line": frame.line, "column": frame.column,
                "selected": self.selected == Some(ix),
            })).collect::<Vec<_>>(),
            "locals": rows(&self.variables),
            "watches": rows(&self.watch_rows),
        })
    }

    /// The shown section as plain text lines, for reading it like a terminal.
    pub fn text_lines(&self) -> Vec<String> {
        if self.frames.is_empty() && self.section != DebugSection::Watch {
            return self.message.lines().map(str::to_string).collect();
        }
        if self.section == DebugSection::CallStack {
            return self.frames.iter().enumerate().map(|(ix, frame)| {
                let selected = if self.selected == Some(ix) { ">" } else { " " };
                let path = frame.path().map(|path| format!(" {}:{}:{}", path.display(), frame.line, frame.column)).unwrap_or_default();
                format!("{selected} {}{path}", frame.name)
            }).collect();
        }
        let rows = if self.section == DebugSection::Locals { &self.variables } else { &self.watch_rows };
        rows.iter().flat_map(|row| {
            format!("{}{} = {}", "  ".repeat(row.depth), row.variable.name, row.variable.value).lines().map(str::to_string).collect::<Vec<_>>()
        }).collect()
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let watch_input = cx.new(|cx| InputState::new(window, cx).placeholder("Add a watch expression"));
        let input_events = cx.subscribe_in(&watch_input, window, |_, input, event: &InputEvent, window, cx| {
            if !matches!(event, InputEvent::PressEnter { .. }) {
                return;
            }
            let expression = input.read(cx).value().trim().to_string();
            if expression.is_empty() {
                return;
            }
            input.update(cx, |input, cx| input.set_value("", window, cx));
            cx.emit(DebugPanelEvent::AddWatch(expression));
        });
        Self {
            client: None,
            frames: Vec::new(),
            selected: None,
            variables: Vec::new(),
            watches: Vec::new(),
            watch_rows: Vec::new(),
            watch_input,
            message: "Not debugging".into(),
            section: DebugSection::CallStack,
            generation: 0,
            watch_generation: 0,
            frames_scroll: UniformListScrollHandle::new(),
            variables_scroll: UniformListScrollHandle::new(),
            watch_scroll: UniformListScrollHandle::new(),
            _subscriptions: vec![input_events],
        }
    }

    /// A program paused with this call stack: show its first frame that has source.
    pub fn show_stop(&mut self, client: Rc<DapClient>, frames: Vec<StackFrame>, cx: &mut Context<Self>) {
        self.client = Some(client);
        self.message = "Paused".into();
        let first = frames.iter().position(|f| f.path().is_some()).unwrap_or(0);
        self.frames = frames;
        if self.frames.is_empty() {
            self.clear("Paused, with no call stack", cx);
            return;
        }
        self.select_frame(first, cx);
    }

    /// Nothing is paused (any more); say why instead.
    pub fn clear(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.generation += 1;
        self.client = None;
        self.frames.clear();
        self.selected = None;
        self.variables.clear();
        self.message = message.into();
        self.refresh_watches(cx);
    }

    /// The workspace's watch expressions changed: show (and evaluate) these.
    pub fn set_watches(&mut self, watches: Vec<String>, cx: &mut Context<Self>) {
        self.watches = watches;
        self.refresh_watches(cx);
    }

    fn select_frame(&mut self, ix: usize, cx: &mut Context<Self>) {
        let (Some(frame), Some(client)) = (self.frames.get(ix).cloned(), self.client.clone()) else { return };
        self.generation += 1;
        self.selected = Some(ix);
        self.variables.clear();
        cx.emit(DebugPanelEvent::ShowFrame(frame.clone()));
        self.refresh_watches(cx);
        let generation = self.generation;
        cx.spawn(async move |this, cx| {
            let Ok(variables) = frame_variables(&client, frame.id).await else { return };
            let _ = this.update(cx, |this, cx| {
                if this.generation == generation {
                    this.variables = variables.into_iter().map(VariableRow::top).collect();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Evaluate the watch expressions in the chosen frame; without one, list them unevaluated.
    fn refresh_watches(&mut self, cx: &mut Context<Self>) {
        self.watch_generation += 1;
        cx.notify();
        let frame = self.selected.and_then(|ix| self.frames.get(ix)).map(|f| f.id);
        let (Some(client), Some(frame_id)) = (self.client.clone(), frame) else {
            self.watch_rows = self.watches.iter().map(|expression| VariableRow::top(unevaluated(expression, String::new()))).collect();
            return;
        };
        let (watches, generation) = (self.watches.clone(), self.watch_generation);
        cx.spawn(async move |this, cx| {
            let mut rows = Vec::with_capacity(watches.len());
            for expression in &watches {
                let variable = evaluate_variable(&client, frame_id, expression).await.unwrap_or_else(|e| unevaluated(expression, format!("{e:#}")));
                rows.push(VariableRow::top(variable));
            }
            let _ = this.update(cx, |this, cx| {
                if this.watch_generation == generation {
                    this.watch_rows = rows;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn rows_mut(&mut self, tree: Tree) -> &mut Vec<VariableRow> {
        match tree {
            Tree::Locals => &mut self.variables,
            Tree::Watch => &mut self.watch_rows,
        }
    }

    fn rows(&self, tree: Tree) -> &[VariableRow] {
        match tree {
            Tree::Locals => &self.variables,
            Tree::Watch => &self.watch_rows,
        }
    }

    fn tree_generation(&self, tree: Tree) -> usize {
        match tree {
            Tree::Locals => self.generation,
            Tree::Watch => self.watch_generation,
        }
    }

    /// Open or close a variable's members.
    fn toggle_variable(&mut self, tree: Tree, ix: usize, cx: &mut Context<Self>) {
        let (client, generation) = (self.client.clone(), self.tree_generation(tree));
        let rows = self.rows_mut(tree);
        let Some(row) = rows.get_mut(ix) else { return };
        if row.expanded {
            row.expanded = false;
            let depth = row.depth;
            let end = rows[ix + 1..].iter().position(|r| r.depth <= depth).map_or(rows.len(), |n| ix + 1 + n);
            rows.drain(ix + 1..end);
            cx.notify();
            return;
        }
        let (Some(client), reference) = (client, row.variable.variables_reference) else { return };
        if reference == 0 {
            return;
        }
        row.expanded = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let members = variables(&client, reference).await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                if this.tree_generation(tree) != generation {
                    return;
                }
                let rows = this.rows_mut(tree);
                // Rows above may have opened or closed meanwhile; find the variable again.
                let Some(ix) = rows.iter().position(|r| r.variable.variables_reference == reference && r.expanded) else { return };
                let depth = rows[ix].depth + 1;
                let members = members.into_iter().map(|variable| VariableRow { variable, depth, expanded: false });
                rows.splice(ix + 1..ix + 1, members);
                cx.notify();
            });
        })
        .detach();
    }

    /// Ask the workspace to stop watching the expression of the Watch tree's row `ix`.
    fn remove_watch_row(&mut self, ix: usize, cx: &mut Context<Self>) {
        let watch = self.watch_rows[..=ix].iter().filter(|r| r.depth == 0).count() - 1;
        cx.emit(DebugPanelEvent::RemoveWatch(watch));
    }

    fn render_frame(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted, hover, active) = (theme.foreground, theme.muted_foreground, theme.list_hover, theme.list_active);
        let frame = &self.frames[ix];
        let location = frame.path().map(|p| format!("{}:{}", paths::file_name(p), frame.line));
        // Frames without source (framework code) are dimmed, as in Visual Studio.
        let name_color = if location.is_some() {
            fg
        } else {
            muted
        };
        h_flex()
            .id(("frame", ix))
            .h(px(ROW_HEIGHT))
            .px_2()
            .gap_2()
            .cursor_pointer()
            .when(self.selected == Some(ix), |el| el.bg(active))
            .hover(|s| s.bg(hover))
            .child(div().flex_1().min_w_0().truncate().text_color(name_color).child(frame.name.clone()))
            .children(location.map(|l| div().flex_none().text_xs().text_color(muted).child(l)))
            .on_click(cx.listener(move |this, _, _, cx| this.select_frame(ix, cx)))
            .into_any_element()
    }

    fn render_variable(&self, tree: Tree, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted, hover) = (theme.foreground, theme.muted_foreground, theme.list_hover);
        let row = &self.rows(tree)[ix];
        let variable = &row.variable;
        let chevron = if variable.variables_reference == 0 {
            div().w(px(12.)).into_any_element()
        } else if row.expanded {
            Icon::new(IconName::ChevronDown).xsmall().text_color(muted).into_any_element()
        } else {
            Icon::new(IconName::ChevronRight).xsmall().text_color(muted).into_any_element()
        };
        let tip = match &variable.type_name {
            Some(type_name) => format!("{}: {type_name}\n{}", variable.name, variable.value),
            None => format!("{}\n{}", variable.name, variable.value),
        };
        let group = SharedString::from(format!("variable-{ix}"));
        let remove = (tree == Tree::Watch && row.depth == 0).then(|| {
            tabs::close_button(("remove-watch", ix), group.clone(), false, TabColors::new(cx)).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.remove_watch_row(ix, cx);
            }))
        });
        h_flex()
            .id(("variable", ix))
            .group(group)
            .h(px(ROW_HEIGHT))
            .pl(px(4. + INDENT * row.depth as f32))
            .pr_2()
            .gap_1()
            .hover(|s| s.bg(hover))
            .when(variable.variables_reference != 0, |el| el.cursor_pointer())
            .child(chevron)
            .child(div().flex_none().max_w(relative(0.45)).truncate().text_color(fg).child(variable.name.clone()))
            .child(div().flex_1().min_w_0().truncate().text_color(muted).child(variable.value.clone()))
            .children(remove)
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_variable(tree, ix, cx)))
            .into_any_element()
    }

    fn show_section(&mut self, section: DebugSection, cx: &mut Context<Self>) {
        self.section = section;
        cx.notify();
    }

    fn variable_list(&self, id: &'static str, tree: Tree, scroll: &UniformListScrollHandle, cx: &mut Context<Self>) -> UniformList {
        let entity = cx.entity();
        uniform_list(id, self.rows(tree).len(), move |range, _, cx| {
            entity.update(cx, |this, cx| range.map(|ix| this.render_variable(tree, ix, cx)).collect::<Vec<_>>())
        })
        .track_scroll(scroll)
    }

    fn render_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        match self.section {
            DebugSection::Watch => v_flex()
                .size_full()
                .child(self.variable_list("watches", Tree::Watch, &self.watch_scroll, cx).flex_1().min_h_0().text_sm())
                .child(div().flex_none().p_1().child(Input::new(&self.watch_input).small()))
                .into_any_element(),
            _ if self.frames.is_empty() => v_flex().size_full().p_3().text_sm().text_color(muted).child(self.message.clone()).into_any_element(),
            DebugSection::Locals => self.variable_list("variables", Tree::Locals, &self.variables_scroll, cx).size_full().text_sm().into_any_element(),
            DebugSection::CallStack => {
                let entity = cx.entity();
                uniform_list("frames", self.frames.len(), move |range, _, cx| {
                    entity.update(cx, |this, cx| range.map(|ix| this.render_frame(ix, cx)).collect::<Vec<_>>())
                })
                .track_scroll(&self.frames_scroll)
                .size_full()
                .text_sm()
                .into_any_element()
            }
        }
    }

    /// The small square tabs at the bottom that choose the section.
    fn render_section_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let border = theme.border;
        let colors = TabColors::new(cx);
        let section_tabs: Vec<_> = DebugSection::ALL
            .into_iter()
            .map(|section| {
                let id = SharedString::from(format!("debug-section-{}", section.title()));
                tabs::square_tab(id.clone(), id, section == self.section, colors)
                    .h(px(SECTION_TAB_HEIGHT))
                    .px_2()
                    .text_xs()
                    .child(section.title())
                    .on_click(cx.listener(move |this, _, _, cx| this.show_section(section, cx)))
            })
            .collect();
        h_flex().flex_none().h(px(SECTION_TAB_HEIGHT)).bg(colors.strip).border_t_1().border_color(border).children(section_tabs)
    }
}

impl Render for DebugPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .child(div().flex_1().min_h_0().child(self.render_section(cx)))
            .child(self.render_section_tabs(cx))
    }
}

/// A watch row that has no value from the debugger: not paused, or it failed (`value` says why).
fn unevaluated(expression: &str, value: String) -> Variable {
    Variable { name: expression.to_string(), value, type_name: None, variables_reference: 0 }
}
