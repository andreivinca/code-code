//! The terminal panel of a workspace: its tabs (shells, the build, the running
//! apps, and the Debug tab while debugging), their lifetime and how the panel is drawn.

use std::path::PathBuf;

use gpui_kit::component::button::Button;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use super::Workspace;
use super::actions::ShowDebug;
use crate::dotnet;
use crate::terminal::{Exit, TerminalEvent, TerminalKind, TerminalView};
use crate::theme;
use crate::ui::buttons;
use crate::ui::tabs::{self, TabColors};

pub(super) struct TermTab {
    pub(super) view: Entity<TerminalView>,
    _subscription: Subscription,
}

impl TermTab {
    pub(super) fn id(&self) -> String {
        format!("terminal:{}", self.view.entity_id().as_u64())
    }
}

impl Workspace {
    /// Open a terminal tab running `command` (the default shell when `None`).
    pub(super) fn add_terminal(
        &mut self,
        kind: TerminalKind,
        title: &str,
        command: Option<(String, Vec<String>)>,
        cwd: PathBuf,
        cx: &mut Context<Self>,
    ) -> Option<Entity<TerminalView>> {
        let parts = match TerminalView::spawn(kind, title, command, cwd) {
            Ok(p) => p,
            Err(e) => {
                self.status = format!("Could not start terminal: {e:#}").into();
                cx.notify();
                return None;
            }
        };
        let view = cx.new(|cx| TerminalView::from_parts(parts, cx));
        self.push_terminal(view.clone(), cx);
        Some(view)
    }

    /// Open a tab showing a program's output as the debugger reports it.
    pub(super) fn add_output_terminal(&mut self, kind: TerminalKind, title: &str, cx: &mut Context<Self>) -> Entity<TerminalView> {
        let view = cx.new(|cx| TerminalView::output(kind, title.to_string(), cx));
        self.push_terminal(view.clone(), cx);
        view
    }

    /// Show `view` as the active tab and follow its events.
    fn push_terminal(&mut self, view: Entity<TerminalView>, cx: &mut Context<Self>) {
        let weak = cx.weak_entity();
        view.update(cx, |v, _| {
            v.on_double_click(move |line, window, cx| {
                if let Some(d) = dotnet::parse_diagnostic(&line) {
                    let _ = weak.update(cx, |this, cx| this.open_at(&d.file, d.line, d.column, window, cx));
                }
            })
        });
        let subscription = cx.subscribe(&view, |this, view, event: &TerminalEvent, cx| this.on_terminal_event(view, event, cx));
        let ix = self.terminals.push(TermTab { view, _subscription: subscription });
        self.terminals.activate(ix);
        self.debug_tab_active = false;
        self.show_terminal = true;
        cx.notify();
    }

    /// Show the Debug tab of the terminal panel; it is there only while debugging.
    pub(super) fn show_debug_tab(&mut self, cx: &mut Context<Self>) {
        if self.debug.is_active() {
            self.debug_tab_active = true;
            self.show_terminal = true;
        }
        cx.notify();
    }

    pub(super) fn new_shell(&mut self, cx: &mut Context<Self>) -> Option<Entity<TerminalView>> {
        let title = self.next_shell_title(cx);
        self.add_terminal(TerminalKind::Shell, &title, None, self.shell_dir(), cx)
    }

    /// Where a new shell starts: the project's folder, else the home folder.
    pub(super) fn shell_dir(&self) -> PathBuf {
        self.project
            .as_ref()
            .map(|p| p.dir().to_path_buf())
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    pub(super) fn close_terminal(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.terminals.remove(ix) else {
            return;
        };
        let (kind, running) = {
            let view = tab.view.read(cx);
            (view.kind.clone(), view.is_running())
        };
        tab.view.update(cx, |v, _| v.kill());
        self.close_debug_output(&tab.view, cx);
        if running {
            match kind {
                TerminalKind::Build => self.on_build_exited(&tab.view, Exit::Killed, cx),
                TerminalKind::Run(name) => self.on_app_exited(&name, Exit::Killed, cx),
                TerminalKind::Shell => {}
            }
        }
        cx.notify();
    }

    /// Close the build and run tabs of the previous F5.
    pub(super) fn remove_managed_terminals(&mut self, cx: &mut Context<Self>) {
        for ix in (0..self.terminals.len()).rev() {
            if self.terminals[ix].view.read(cx).kind != TerminalKind::Shell {
                self.close_terminal(ix, cx);
            }
        }
    }

    pub(super) fn kill_all_terminals(&mut self, cx: &mut Context<Self>) {
        for tab in self.terminals.iter() {
            tab.view.update(cx, |v, _| v.kill());
        }
    }

    /// The terminal of the last build, if its tab is still there.
    pub(super) fn build_terminal<'a>(&self, cx: &'a App) -> Option<&'a TerminalView> {
        self.terminals.iter().map(|t| t.view.read(cx)).find(|v| v.kind == TerminalKind::Build)
    }

    fn on_terminal_event(&mut self, view: Entity<TerminalView>, event: &TerminalEvent, cx: &mut Context<Self>) {
        let TerminalEvent::Exited(exit) = event;
        let kind = view.read(cx).kind.clone();
        match kind {
            TerminalKind::Build => self.on_build_exited(&view, *exit, cx),
            TerminalKind::Run(name) => self.on_app_exited(&name, *exit, cx),
            TerminalKind::Shell => {
                // Closing the shell (`exit`) closes its tab.
                if let Some(ix) = self.terminals.position(|t| t.view == view) {
                    self.close_terminal(ix, cx);
                }
            }
        }
        cx.notify();
    }

    /// Show or hide the panel; showing it focuses a terminal, starting one if there is none.
    pub(super) fn toggle_terminal_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_terminal = !self.show_terminal;
        if self.show_terminal {
            if self.terminals.is_empty() {
                self.new_shell(cx);
            }
            self.focus_terminal(window, cx);
        }
        cx.notify();
    }

    pub(super) fn new_terminal_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.new_shell(cx).is_some() {
            self.focus_terminal(window, cx);
        }
    }

    pub(super) fn focus_terminal(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.terminals.active() {
            let handle = tab.view.read(cx).focus_handle(cx);
            handle.focus(window, cx);
        }
    }

    pub(super) fn render_terminal_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, background) = (theme.muted_foreground, theme.background);
        let colors = TabColors::new(cx);
        let debugging = self.debug.is_active();
        let debug_shown = debugging && self.debug_tab_active;
        let debug_tab = debugging.then(|| {
            tabs::tab("debug-tab", "debug-tab".into(), debug_shown, colors)
                .child(Icon::new(gpui_kit::assets::IconName::Bug).xsmall().text_color(muted))
                .child("Debug")
                .tooltip(|window, cx| Tooltip::new("Debug").action(&ShowDebug, None).build(window, cx))
                .on_click(cx.listener(|this, _, _, cx| this.show_debug_tab(cx)))
        });
        let tabs: Vec<_> = self
            .terminals
            .iter()
            .enumerate()
            .map(|(ix, tab)| {
                let view = tab.view.read(cx);
                let is_active = !debug_shown && Some(ix) == self.terminals.active_index();
                let group: SharedString = format!("terminal-tab-{ix}").into();
                let icon = match &view.kind {
                    TerminalKind::Shell => IconName::SquareTerminal,
                    TerminalKind::Build => IconName::Settings,
                    TerminalKind::Run(_) => IconName::Play,
                };
                let color: Hsla = match view.exit() {
                    None if view.kind != TerminalKind::Shell => rgb(theme::RUNNING).into(),
                    Some(Exit::Code(code)) if code != 0 => rgb(theme::ERROR).into(),
                    _ => muted,
                };
                let close = tabs::close_button(("close-terminal", ix), group.clone(), is_active, colors).on_click(cx.listener(
                    move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.close_terminal(ix, cx);
                    },
                ));
                tabs::tab(("terminal-tab", ix), group, is_active, colors)
                    .child(Icon::new(icon).xsmall().text_color(color))
                    .child(div().max_w(px(220.)).truncate().child(view.title.clone()))
                    .child(close)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.terminals.activate(ix);
                        this.debug_tab_active = false;
                        this.focus_terminal(window, cx);
                        cx.notify();
                    }))
                    .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, _, cx| this.close_terminal(ix, cx)))
            })
            .collect();
        let body = if debug_shown {
            Some(self.debug_panel.clone().into_any_element())
        } else {
            self.terminals.active().map(|t| t.view.clone().into_any_element())
        };
        v_flex()
            .size_full()
            .bg(background)
            .child(
                h_flex()
                    .h(tabs::TAB_HEIGHT + px(6.))
                    .flex_none()
                    .bg(colors.strip)
                    .child(
                        tabs::strip("terminal-tabs").flex_1().min_w_0().children(debug_tab).children(tabs).child(
                            // Right after the last tab, centered on the tabs' height.
                            h_flex().flex_none().h(tabs::TAB_HEIGHT).ml_1().items_center().child(
                                buttons::ghost_button(Button::new("new-terminal"))
                                    .icon(IconName::Plus)
                                    .xsmall()
                                    .tooltip("New Terminal (Ctrl+Shift+`)")
                                    .on_click(cx.listener(|this, _, window, cx| this.new_terminal_tab(window, cx))),
                            ),
                        ),
                    ),
            )
            .child(div().flex_1().min_h_0().children(body))
    }
}
