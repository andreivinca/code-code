//! A live view of one remote PTY. Leaving the view drops the subscription,
//! while only the close button ends the process.
mod input;

use anyhow::Result;
use code_code_core::terminal::{TerminalScreen as Grid, TerminalSize};
use code_code_core::workspace::TerminalAction;
use code_code_remote_client::Session;
use code_code_terminal_ui::{GridStyle, TermMode, key_to_bytes};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use tokio::sync::mpsc;

use super::{Ask, PhoneScreen, ui};
use crate::machine::Machine;
use crate::phone::colors::Palette;
use crate::tools::{self, Target, Terminal};

const LINE_HEIGHT: f32 = 18.;

pub(super) struct TerminalScreen {
    machine: Entity<Machine>,
    target: Target,
    terminal: Terminal,
    grid: Grid,
    size: Option<TerminalSize>,
    fit: Option<TerminalSize>,
    seen: Option<Session>,
    actions: Option<mpsc::Sender<TerminalAction>>,
    watching: Option<Task<()>>,
    closing: Option<Task<()>>,
    error: Option<String>,
    focus: FocusHandle,
    control: bool,
    composing: String,
    scroll: f32,
}

impl EventEmitter<Ask> for TerminalScreen {}

impl PhoneScreen for TerminalScreen {
    fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if visible && self.watching.is_none() {
            self.watch(cx);
        } else if !visible {
            self.watching = None;
            self.disconnect();
        }
    }
}

impl TerminalScreen {
    pub(super) fn new(machine: Entity<Machine>, target: Target, terminal: Terminal, _: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            machine, target, terminal, grid: Grid::default(), size: None, fit: None, seen: None,
            actions: None, watching: None, closing: None, error: None, focus: cx.focus_handle(),
            control: false, composing: String::new(), scroll: 0.,
        }
    }

    fn disconnect(&mut self) {
        self.closing = None;
        self.actions = None;
        self.seen = None;
        self.fit = None;
        self.size = None;
        self.scroll = 0.;
        self.control = false;
        self.composing.clear();
    }

    fn watch(&mut self, cx: &mut Context<Self>) {
        let path = self.target.project.path.clone();
        let thread = self.target.thread.as_ref().map(|t| (t.id.clone(), t.revision));
        let tab = self.terminal.id.clone();
        self.error = None;
        let opening = self.machine.read(cx).with_session(move |session| async move {
            let view = session.watch_terminal(path, thread, tab).await?;
            Ok((session, view))
        });
        self.watching = Some(cx.spawn(async move |this, cx| {
            let follow = async {
                let (session, mut view) = opening.await?;
                while let Some((size, grid)) = view.next_frame().await? {
                    this.update(cx, |screen, cx| {
                        if screen.actions.is_none() {
                            screen.actions = Some(view.input());
                            screen.seen = Some(session.clone());
                        }
                        screen.size = Some(size);
                        screen.grid = grid;
                        cx.notify();
                    })?;
                }
                Ok(())
            };
            let result: Result<()> = follow.await;
            let _ = this.update(cx, |screen, cx| {
                screen.disconnect();
                match result {
                    Ok(()) => cx.emit(Ask::Back),
                    Err(error) => screen.error = Some(format!("{error:#}")),
                }
                cx.notify();
            });
        }));
    }

    fn act(&mut self, action: TerminalAction, cx: &mut Context<Self>) {
        if let Some(send) = &self.actions && send.try_send(action).is_err() {
            self.watching = None;
            self.disconnect();
            self.error = Some("Terminal input stalled. Reconnect to check what arrived.".into());
            cx.notify();
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        let (Some(seen), None) = (self.seen.clone(), &self.closing) else {
            return;
        };
        let (target, id) = (self.target.clone(), self.terminal.id.clone());
        let closing = self.machine.read(cx).change(&seen, move |session| tools::close_terminal(session, target, id));
        self.closing = Some(cx.spawn(async move |this, cx| {
            let result = closing.await;
            let _ = this.update(cx, |screen, cx| {
                screen.closing = None;
                if let Err(error) = result {
                    screen.error = Some(format!("{error:#}"));
                    cx.notify();
                } else {
                    screen.watching = None;
                    cx.emit(Ask::Back);
                }
            });
        }));
        cx.notify();
    }

    fn key(&mut self, mut key: Keystroke, cx: &mut Context<Self>) {
        key.modifiers.control |= std::mem::take(&mut self.control);
        let mode = TermMode::from_bits_truncate(self.grid.mode);
        if let Some(bytes) = key_to_bytes(&key, mode.contains(TermMode::APP_CURSOR)) {
            self.act(TerminalAction::Type(bytes), cx);
            cx.stop_propagation();
        }
        cx.notify();
    }

    fn shortcuts(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let keys = [("escape", "Esc"), ("tab", "Tab"), ("ctrl", "Ctrl"), ("left", "←"), ("up", "↑"), ("down", "↓"), ("right", "→"), ("enter", "↵")];
        h_flex().flex_none().w_full().h(p.touch).bg(p.elevated).children(keys.map(|(key, label)| {
            let active = key == "ctrl" && self.control;
            h_flex().id(SharedString::from(format!("terminal-{key}"))).flex_1().h_full().justify_center()
                .text_color(if active {
                    p.background
                } else {
                    p.foreground
                })
                .bg(if active {
                    p.accent
                } else {
                    p.elevated
                })
                .active(|d| d.opacity(0.65)).child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.focus.focus(window, cx);
                    if key == "ctrl" {
                        this.control = !this.control;
                        cx.notify();
                    } else {
                        this.key(Keystroke::parse(key).unwrap(), cx);
                    }
                })).test_support()
        }))
    }
}

impl Render for TerminalScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let ready = self.actions.is_some();
        let close = ui::header_button("close-terminal", IconName::Close, "Close terminal", &p)
            .disabled(!ready || self.closing.is_some()).on_click(cx.listener(|this, _, _, cx| this.close(cx)));
        let header = ui::header(Some(ui::back(cx)), self.terminal.title.clone(), Some(close.into_any_element()), &p);
        let mut page = v_flex().size_full().child(header);
        if let Some(error) = &self.error {
            page = page.child(ui::note(error.clone(), p.danger, &p));
        }
        if !ready {
            return if self.error.is_some() {
                page.child(ui::action("retry-terminal", "Reconnect", true, &p).on_click(cx.listener(|this, _, _, cx| this.watch(cx))))
            } else {
                page.child(ui::note("Connecting…", p.muted_foreground, &p))
            };
        }

        let font = gpui_kit::font(p.mono.clone());
        let font_id = window.text_system().resolve_font(&font);
        let width = window.text_system().advance(font_id, p.mono_size, 'm').map_or(8., |s| f32::from(s.width)).max(1.);
        let style = GridStyle {
            font, font_size: p.mono_size, cell_width: width, line_height: LINE_HEIGHT,
            foreground: p.foreground, background: p.background, selection: p.hover,
        };
        let view = cx.entity();
        let focus = self.focus.clone();
        let measured = self.fit;
        let input = canvas(|_, _, _| {}, move |bounds, _, window, cx| {
            let fit = TerminalSize {
                columns: (f32::from(bounds.size.width) / width).floor().max(2.) as usize,
                lines: (f32::from(bounds.size.height) / LINE_HEIGHT).floor().max(1.) as usize,
                cell_width: width as u16, cell_height: LINE_HEIGHT as u16,
            };
            if measured != Some(fit) {
                let view = view.clone();
                window.on_next_frame(move |_, cx| view.update(cx, |this, cx| {
                    if this.actions.is_some() && this.fit != Some(fit) {
                        this.fit = Some(fit);
                        this.act(TerminalAction::Resize(fit), cx);
                        cx.notify();
                    }
                }));
            }
            window.handle_input(&focus, ElementInputHandler::new(bounds, view.clone()), cx);
        }).absolute().size_full();
        let mut grid = div().id("terminal-grid").relative().flex_1().min_h_0().overflow_hidden()
            .track_focus(&self.focus).key_context("Terminal")
            .on_click(cx.listener(|this, _, window, cx| {
                this.focus.focus(window, cx);
                window.request_virtual_keyboard();
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| this.key(event.keystroke.clone(), cx)))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                this.scroll += f32::from(event.delta.pixel_delta(px(LINE_HEIGHT)).y) / LINE_HEIGHT;
                let rows = this.scroll.trunc() as i32;
                this.scroll -= rows as f32;
                if rows != 0 {
                    this.act(TerminalAction::Scroll(rows), cx);
                }
                cx.stop_propagation();
            }))
            .child(style.draw(self.grid.clone(), self.focus.is_focused(window))).child(input).test_support();

        if let (Some(fit), Some(size)) = (self.fit, self.size) && (size.columns, size.lines) != (fit.columns, fit.lines) {
            grid = grid.child(div().absolute().top_1().right_1().child(ui::action("fit-terminal", "Fit to screen", false, &p)
                .on_click(cx.listener(move |this, _, _, cx| this.act(TerminalAction::Resize(fit), cx)))));
        }
        page.child(grid).child(self.shortcuts(&p, cx))
    }
}
