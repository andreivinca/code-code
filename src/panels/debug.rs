//! The Debug panel: the call stack of the paused program and the local
//! variables of the frame chosen in it, expanded on demand. It asks the
//! debugger itself and tells the workspace which frame to show in the editor.

use std::rc::Rc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use crate::debugger::{DapClient, StackFrame, Variable, frame_variables, variables};
use crate::paths;

const ROW_HEIGHT: f32 = 22.;
const INDENT: f32 = 14.;

pub enum DebugPanelEvent {
    /// Show where this frame is in the editor.
    ShowFrame(StackFrame),
}

/// A variable as a row of the Locals tree.
struct VariableRow {
    variable: Variable,
    depth: usize,
    expanded: bool,
}

pub struct DebugPanel {
    /// The debugger of the paused program, while one is paused.
    client: Option<Rc<DapClient>>,
    frames: Vec<StackFrame>,
    selected: Option<usize>,
    variables: Vec<VariableRow>,
    /// Shown when no program is paused.
    message: SharedString,
    /// Changes with every stop and every frame chosen, so answers that arrive
    /// for an earlier one are dropped.
    generation: usize,
    frames_scroll: UniformListScrollHandle,
    variables_scroll: UniformListScrollHandle,
}

impl EventEmitter<DebugPanelEvent> for DebugPanel {}

impl DebugPanel {
    pub fn new() -> Self {
        Self {
            client: None,
            frames: Vec::new(),
            selected: None,
            variables: Vec::new(),
            message: "Not debugging".into(),
            generation: 0,
            frames_scroll: UniformListScrollHandle::new(),
            variables_scroll: UniformListScrollHandle::new(),
        }
    }

    /// A program paused with this call stack: show its first frame that has source.
    pub fn show_stop(&mut self, client: Rc<DapClient>, frames: Vec<StackFrame>, cx: &mut Context<Self>) {
        self.client = Some(client);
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
        cx.notify();
    }

    fn select_frame(&mut self, ix: usize, cx: &mut Context<Self>) {
        let (Some(frame), Some(client)) = (self.frames.get(ix).cloned(), self.client.clone()) else { return };
        self.generation += 1;
        self.selected = Some(ix);
        self.variables.clear();
        cx.emit(DebugPanelEvent::ShowFrame(frame.clone()));
        cx.notify();
        let generation = self.generation;
        cx.spawn(async move |this, cx| {
            let Ok(variables) = frame_variables(&client, frame.id).await else { return };
            let _ = this.update(cx, |this, cx| {
                if this.generation == generation {
                    this.variables = variables.into_iter().map(|variable| VariableRow { variable, depth: 0, expanded: false }).collect();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Open or close a variable's members.
    fn toggle_variable(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(row) = self.variables.get_mut(ix) else { return };
        if row.expanded {
            row.expanded = false;
            let depth = row.depth;
            let end = self.variables[ix + 1..].iter().position(|r| r.depth <= depth).map_or(self.variables.len(), |n| ix + 1 + n);
            self.variables.drain(ix + 1..end);
            cx.notify();
            return;
        }
        let (Some(client), reference) = (self.client.clone(), row.variable.variables_reference) else { return };
        if reference == 0 {
            return;
        }
        row.expanded = true;
        cx.notify();
        let generation = self.generation;
        cx.spawn(async move |this, cx| {
            let members = variables(&client, reference).await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                // Rows above may have opened or closed meanwhile; find the variable again.
                let Some(ix) = this.variables.iter().position(|r| r.variable.variables_reference == reference && r.expanded) else { return };
                let depth = this.variables[ix].depth + 1;
                let rows = members.into_iter().map(|variable| VariableRow { variable, depth, expanded: false });
                this.variables.splice(ix + 1..ix + 1, rows);
                cx.notify();
            });
        })
        .detach();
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

    fn render_variable(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted, hover) = (theme.foreground, theme.muted_foreground, theme.list_hover);
        let row = &self.variables[ix];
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
        h_flex()
            .id(("variable", ix))
            .h(px(ROW_HEIGHT))
            .pl(px(4. + INDENT * row.depth as f32))
            .pr_2()
            .gap_1()
            .hover(|s| s.bg(hover))
            .when(variable.variables_reference != 0, |el| el.cursor_pointer())
            .child(chevron)
            .child(div().flex_none().max_w(relative(0.45)).truncate().text_color(fg).child(variable.name.clone()))
            .child(div().flex_1().min_w_0().truncate().text_color(muted).child(variable.value.clone()))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_variable(ix, cx)))
            .into_any_element()
    }
}

impl Render for DebugPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let header = |title: &'static str| {
            div().flex_none().px_2().py_1().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(muted).border_b_1().border_color(border).child(title)
        };
        if self.frames.is_empty() {
            return v_flex().size_full().p_3().text_sm().text_color(muted).child(self.message.clone()).into_any_element();
        }
        let entity = cx.entity();
        let frames = uniform_list("frames", self.frames.len(), {
            let entity = entity.clone();
            move |range, _, cx| entity.update(cx, |this, cx| range.map(|ix| this.render_frame(ix, cx)).collect::<Vec<_>>())
        })
        .track_scroll(&self.frames_scroll)
        .flex_1()
        .min_h_0()
        .text_sm();
        let variables = uniform_list("variables", self.variables.len(), move |range, _, cx| {
            entity.update(cx, |this, cx| range.map(|ix| this.render_variable(ix, cx)).collect::<Vec<_>>())
        })
        .track_scroll(&self.variables_scroll)
        .flex_1()
        .min_h_0()
        .text_sm();
        v_flex()
            .size_full()
            .child(header("CALL STACK"))
            .child(v_flex().flex_1().min_h_0().child(frames))
            .child(div().border_t_1().border_color(border).child(header("LOCALS")))
            .child(v_flex().flex_1().min_h_0().child(variables))
            .into_any_element()
    }
}
