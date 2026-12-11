//! The Debug tab: the call stack of the paused program and the local
//! variables of the frame chosen in it, expanded on demand, and the watch
//! expressions evaluated in that frame. It shows one section at a time, chosen
//! with the small tabs at its bottom. The workspace holds all of it; the panel
//! draws it and passes clicks and new watch expressions on.

use code_code_core::paths;
use code_code_core::handle::WeakWorkspaceHandle;
use code_code_core::workspace::{Command, DebugSection, DebugView, VariableTree};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::ui::tabs::{self, TabColors};

const ROW_HEIGHT: f32 = 22.;
const INDENT: f32 = 14.;
const SECTION_TAB_HEIGHT: f32 = 24.;

pub struct DebugPanel {
    /// The workspace whose debugger the panel shows.
    workspace: WeakWorkspaceHandle,
    /// Where a new watch expression is typed.
    watch_input: Entity<InputState>,
    frames_scroll: UniformListScrollHandle,
    variables_scroll: UniformListScrollHandle,
    watch_scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl DebugPanel {
    pub fn new(workspace: WeakWorkspaceHandle, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let watch_input = cx.new(|cx| InputState::new(window, cx).placeholder("Add a watch expression"));
        let input_events = cx.subscribe_in(&watch_input, window, |this, input, event: &InputEvent, window, cx| {
            if !matches!(event, InputEvent::PressEnter { .. }) {
                return;
            }
            let expression = input.read(cx).value().trim().to_string();
            if expression.is_empty() {
                return;
            }
            input.update(cx, |input, cx| input.set_value("", window, cx));
            this.send(Command::AddWatch { expression });
        });
        Self {
            workspace,
            watch_input,
            frames_scroll: UniformListScrollHandle::new(),
            variables_scroll: UniformListScrollHandle::new(),
            watch_scroll: UniformListScrollHandle::new(),
            _subscriptions: vec![input_events],
        }
    }

    /// Pass what the user did on to the workspace; it says when it changed, and the panel is drawn again.
    fn send(&self, command: Command) {
        if let Some(workspace) = self.workspace.upgrade() {
            drop(workspace.send(command));
        }
    }

    /// Read the workspace's Debug tab state, while the workspace is there.
    fn read_view<R: Default>(&self, read: impl FnOnce(&DebugView) -> R) -> R {
        self.workspace.upgrade().map(|w| read(w.read().debug_view())).unwrap_or_default()
    }

    fn render_frame(&self, view: &DebugView, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted, hover, active) = (theme.foreground, theme.muted_foreground, theme.list_hover, theme.list_active);
        let frame = &view.frames()[ix];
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
            .when(view.selected_frame() == Some(ix), |el| el.bg(active))
            .hover(|s| s.bg(hover))
            .child(div().flex_1().min_w_0().truncate().text_color(name_color).child(frame.name.clone()))
            .children(location.map(|l| div().flex_none().text_xs().text_color(muted).child(l)))
            .on_click(cx.listener(move |this, _, _, _| this.send(Command::SelectFrame { ix })))
            .into_any_element()
    }

    fn render_variable(&self, view: &DebugView, tree: VariableTree, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted, hover) = (theme.foreground, theme.muted_foreground, theme.list_hover);
        let row = &view.rows(tree)[ix];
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
        let remove = (tree == VariableTree::Watch && row.depth == 0).then(|| {
            tabs::close_button(("remove-watch", ix), group.clone(), false, TabColors::new(cx)).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.send(Command::RemoveWatchRow { ix });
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
            .on_click(cx.listener(move |this, _, _, _| this.send(Command::ToggleVariable { tree, ix })))
            .into_any_element()
    }

    fn variable_list(&self, id: &'static str, tree: VariableTree, scroll: &UniformListScrollHandle, cx: &mut Context<Self>) -> UniformList {
        let entity = cx.entity();
        let count = self.read_view(|view| view.rows(tree).len());
        uniform_list(id, count, move |range, _, cx| {
            entity.update(cx, |this, cx| {
                let Some(workspace) = this.workspace.upgrade() else {
                    return Vec::new();
                };
                let workspace = workspace.read();
                let view = workspace.debug_view();
                range.filter(|ix| *ix < view.rows(tree).len()).map(|ix| this.render_variable(view, tree, ix, cx)).collect::<Vec<_>>()
            })
        })
        .track_scroll(scroll)
    }

    fn render_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let (muted, border) = (cx.theme().muted_foreground, cx.theme().border);
        let (section, message, frame_count) = self.read_view(|view| (view.section(), view.message().to_string(), view.frames().len()));
        match section {
            DebugSection::Watch => v_flex()
                .size_full()
                .child(self.variable_list("watches", VariableTree::Watch, &self.watch_scroll, cx).flex_1().min_h_0().text_sm())
                .child(
                    h_flex()
                        .flex_none()
                        .h(tabs::STRIP_HEIGHT)
                        .border_t_1()
                        .border_color(border)
                        .child(Input::new(&self.watch_input).appearance(false).flex_1().px_3()),
                )
                .into_any_element(),
            _ if frame_count == 0 => v_flex().size_full().p_3().text_sm().text_color(muted).child(message).into_any_element(),
            DebugSection::Locals => self.variable_list("variables", VariableTree::Locals, &self.variables_scroll, cx).size_full().text_sm().into_any_element(),
            DebugSection::CallStack => {
                let entity = cx.entity();
                uniform_list("frames", frame_count, move |range, _, cx| {
                    entity.update(cx, |this, cx| {
                        let Some(workspace) = this.workspace.upgrade() else {
                            return Vec::new();
                        };
                        let workspace = workspace.read();
                        let view = workspace.debug_view();
                        range.filter(|ix| *ix < view.frames().len()).map(|ix| this.render_frame(view, ix, cx)).collect::<Vec<_>>()
                    })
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
        let shown = self.read_view(DebugView::section);
        let section_tabs: Vec<_> = DebugSection::ALL
            .into_iter()
            .map(|section| {
                let id = SharedString::from(format!("debug-section-{}", section.title()));
                tabs::square_tab(id.clone(), id, section == shown, colors)
                    .h(px(SECTION_TAB_HEIGHT))
                    .px_2()
                    .text_xs()
                    .child(section.title())
                    .on_click(cx.listener(move |this, _, _, _| this.send(Command::SelectDebugSection { section })))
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
