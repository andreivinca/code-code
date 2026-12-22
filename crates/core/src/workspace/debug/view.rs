//! What the Debug tab shows: the call stack of the paused program and the local
//! variables of the frame chosen in it, expanded on demand, and the watch
//! expressions evaluated in that frame. One section is shown at a time.

use std::rc::Rc;

use serde::{Deserialize, Serialize};

use crate::debugger::{DapClient, StackFrame, Variable, evaluate_variable, frame_variables, variables};
use crate::runtime;
use crate::workspace::Workspace;

/// The sections of the Debug tab, one shown at a time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DebugSection {
    #[default]
    CallStack,
    Locals,
    Watch,
}

impl DebugSection {
    pub const ALL: [Self; 3] = [Self::CallStack, Self::Locals, Self::Watch];

    pub fn title(self) -> &'static str {
        match self {
            Self::CallStack => "Call Stack",
            Self::Locals => "Locals",
            Self::Watch => "Watch",
        }
    }

    /// The section's name, as MCP tools take it.
    pub fn name(self) -> &'static str {
        match self {
            Self::CallStack => "call_stack",
            Self::Locals => "locals",
            Self::Watch => "watch",
        }
    }

    /// The section named `name` (call_stack, locals or watch).
    pub fn named(name: &str) -> anyhow::Result<Self> {
        Self::ALL
            .into_iter()
            .find(|section| section.name() == name)
            .ok_or_else(|| anyhow::anyhow!("Unknown Debug section '{name}': call_stack, locals or watch"))
    }
}

/// The variable trees of the Debug tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum VariableTree {
    Locals,
    /// A top row per watch expression, with the members opened under it.
    Watch,
}

/// A variable as a row of the Locals or Watch tree.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct VariableRow {
    pub variable: Variable,
    pub depth: usize,
    pub expanded: bool,
}

impl VariableRow {
    fn top(variable: Variable) -> Self {
        Self { variable, depth: 0, expanded: false }
    }
}

/// What the Debug tab shows. Frontends of another process get a copy, without the
/// debugger itself: only the engine that runs the program asks it things.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct DebugView {
    frames: Vec<StackFrame>,
    selected: Option<usize>,
    variables: Vec<VariableRow>,
    watch_rows: Vec<VariableRow>,
    /// Shown when no program is paused.
    message: String,
    /// The section on show.
    section: DebugSection,
}

/// Where the engine that runs the program reads the Debug tab's rows from, and
/// which answers are still for what the tab shows.
#[derive(Default)]
pub(in crate::workspace) struct DebugViewSource {
    /// The debugger of the paused program, while one is paused.
    client: Option<Rc<DapClient>>,
    /// The scopes whose variables the paused program's plugin leaves out.
    skipped_scopes: Vec<String>,
    /// Changes with every stop and every frame chosen, so answers that arrive
    /// for an earlier one are dropped.
    generation: usize,
    /// As `generation`, for the Watch tree, which also changes with the expressions.
    watch_generation: usize,
}

impl DebugViewSource {
    fn tree_generation(&self, tree: VariableTree) -> usize {
        match tree {
            VariableTree::Locals => self.generation,
            VariableTree::Watch => self.watch_generation,
        }
    }
}

impl Default for DebugView {
    fn default() -> Self {
        Self {
            frames: Vec::new(),
            selected: None,
            variables: Vec::new(),
            watch_rows: Vec::new(),
            message: "Not debugging".into(),
            section: DebugSection::CallStack,
        }
    }
}

impl DebugView {
    pub fn section(&self) -> DebugSection {
        self.section
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn frames(&self) -> &[StackFrame] {
        &self.frames
    }

    /// The frame chosen in the call stack.
    pub fn selected_frame(&self) -> Option<usize> {
        self.selected
    }

    pub fn rows(&self, tree: VariableTree) -> &[VariableRow] {
        match tree {
            VariableTree::Locals => &self.variables,
            VariableTree::Watch => &self.watch_rows,
        }
    }

    fn rows_mut(&mut self, tree: VariableTree) -> &mut Vec<VariableRow> {
        match tree {
            VariableTree::Locals => &mut self.variables,
            VariableTree::Watch => &mut self.watch_rows,
        }
    }

    /// The shown section as plain text lines, for reading it like a terminal.
    pub fn text_lines(&self) -> Vec<String> {
        if self.frames.is_empty() && self.section != DebugSection::Watch {
            return self.message.lines().map(str::to_string).collect();
        }
        if self.section == DebugSection::CallStack {
            return self.frames.iter().enumerate().map(|(ix, frame)| {
                let selected = if self.selected == Some(ix) {
                    ">"
                } else {
                    " "
                };
                let path = frame.path().map(|path| format!(" {}:{}:{}", path.display(), frame.line, frame.column)).unwrap_or_default();
                format!("{selected} {}{path}", frame.name)
            }).collect();
        }
        let rows = if self.section == DebugSection::Locals {
            &self.variables
        } else {
            &self.watch_rows
        };
        rows.iter().flat_map(|row| {
            format!("{}{} = {}", "  ".repeat(row.depth), row.variable.name, row.variable.value).lines().map(str::to_string).collect::<Vec<_>>()
        }).collect()
    }
}

impl Workspace {
    /// A program paused with this call stack: show its first frame that has source.
    pub(in crate::workspace) fn show_stop(&mut self, client: Rc<DapClient>, skipped_scopes: Vec<String>, frames: Vec<StackFrame>) {
        self.debug_source.client = Some(client);
        self.debug_source.skipped_scopes = skipped_scopes;
        let view = &mut self.debug_view;
        view.message = "Paused".into();
        let first = frames.iter().position(|f| f.path().is_some()).unwrap_or(0);
        view.frames = frames;
        if view.frames.is_empty() {
            self.clear_debug_view("Paused, with no call stack");
            return;
        }
        self.select_frame(first);
    }

    /// Nothing is paused (any more); say why instead.
    pub(in crate::workspace) fn clear_debug_view(&mut self, message: &str) {
        self.debug_source.generation += 1;
        self.debug_source.client = None;
        let view = &mut self.debug_view;
        view.frames.clear();
        view.selected = None;
        view.variables.clear();
        view.message = message.to_string();
        self.refresh_watches();
    }

    /// Show the section `section` of the Debug tab.
    pub fn select_debug_section(&mut self, section: DebugSection) {
        self.debug_view.section = section;
        self.changed();
    }

    /// Choose frame `ix` of the call stack: show its statement and read its variables.
    pub fn select_frame(&mut self, ix: usize) {
        let (view, source) = (&mut self.debug_view, &mut self.debug_source);
        let (Some(frame), Some(client)) = (view.frames.get(ix).cloned(), source.client.clone()) else {
            return;
        };
        source.generation += 1;
        view.selected = Some(ix);
        view.variables.clear();
        let generation = source.generation;
        let skipped_scopes = source.skipped_scopes.clone();
        self.show_frame(&frame);
        self.refresh_watches();
        let this = self.this.clone();
        runtime::spawn(async move {
            let Ok(variables) = frame_variables(&client, frame.id, &skipped_scopes).await else {
                return;
            };
            let _ = this.update(|this| {
                if this.debug_source.generation == generation {
                    this.debug_view.variables = variables.into_iter().map(VariableRow::top).collect();
                    this.changed();
                }
            });
        })
        .detach();
    }

    /// Evaluate the watch expressions in the chosen frame; without one, list them unevaluated.
    pub(in crate::workspace) fn refresh_watches(&mut self) {
        let (view, source) = (&mut self.debug_view, &mut self.debug_source);
        source.watch_generation += 1;
        let frame = view.selected.and_then(|ix| view.frames.get(ix)).map(|f| f.id);
        let (Some(client), Some(frame_id)) = (source.client.clone(), frame) else {
            view.watch_rows = self.watches.iter().map(|expression| VariableRow::top(unevaluated(expression, String::new()))).collect();
            self.changed();
            return;
        };
        let (watches, generation) = (self.watches.clone(), source.watch_generation);
        self.changed();
        let this = self.this.clone();
        runtime::spawn(async move {
            let mut rows = Vec::with_capacity(watches.len());
            for expression in &watches {
                let variable = evaluate_variable(&client, frame_id, expression).await.unwrap_or_else(|e| unevaluated(expression, format!("{e:#}")));
                rows.push(VariableRow::top(variable));
            }
            let _ = this.update(|this| {
                if this.debug_source.watch_generation == generation {
                    this.debug_view.watch_rows = rows;
                    this.changed();
                }
            });
        })
        .detach();
    }

    /// Open or close the members of the variable at row `ix` of `tree`.
    pub fn toggle_variable(&mut self, tree: VariableTree, ix: usize) {
        let (client, generation) = (self.debug_source.client.clone(), self.debug_source.tree_generation(tree));
        let rows = self.debug_view.rows_mut(tree);
        let Some(row) = rows.get_mut(ix) else {
            return;
        };
        if row.expanded {
            row.expanded = false;
            let depth = row.depth;
            let end = rows[ix + 1..].iter().position(|r| r.depth <= depth).map_or(rows.len(), |n| ix + 1 + n);
            rows.drain(ix + 1..end);
            self.changed();
            return;
        }
        let (Some(client), reference) = (client, row.variable.variables_reference) else {
            return;
        };
        if reference == 0 {
            return;
        }
        row.expanded = true;
        self.changed();
        let this = self.this.clone();
        runtime::spawn(async move {
            let members = variables(&client, reference).await.unwrap_or_default();
            let _ = this.update(|this| {
                if this.debug_source.tree_generation(tree) != generation {
                    return;
                }
                let rows = this.debug_view.rows_mut(tree);
                // Rows above may have opened or closed meanwhile; find the variable again.
                let Some(ix) = rows.iter().position(|r| r.variable.variables_reference == reference && r.expanded) else {
                    return;
                };
                let depth = rows[ix].depth + 1;
                let members = members.into_iter().map(|variable| VariableRow { variable, depth, expanded: false });
                rows.splice(ix + 1..ix + 1, members);
                this.changed();
            });
        })
        .detach();
    }

    /// Stop watching the expression of the Watch tree's row `ix`.
    pub fn remove_watch_row(&mut self, ix: usize) {
        let Some(rows) = self.debug_view.watch_rows.get(..=ix) else {
            return;
        };
        let watch = rows.iter().filter(|r| r.depth == 0).count() - 1;
        self.remove_watch_at(watch);
    }
}

/// A watch row that has no value from the debugger: not paused, or it failed (`value` says why).
fn unevaluated(expression: &str, value: String) -> Variable {
    Variable { name: expression.to_string(), value, type_name: None, variables_reference: 0 }
}
