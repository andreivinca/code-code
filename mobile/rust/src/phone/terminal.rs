//! A shell of a project, on the whole screen: its last lines, read again
//! every second while it shows and kept scrolled to the end, and under them
//! a line to type in it. Closed here (×) or by itself (`exit`), the screen
//! goes back, the shell gone from the project's list.

use std::time::Duration;

use anyhow::Result;
use code_code_core::plugin::remote::RemoteProjectInfo;
use code_code_remote_client::Session;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, ScrollHandle, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, TestSupportExt as _, Window, div, px,
};

use super::{Ask, PhoneScreen, ui};
use crate::keyboard::{self, Field, Followed};
use crate::machine::Machine;
use crate::phone::colors::Palette;
use crate::tools::{self, Output, Terminal};

/// How often the shown screen reads the shell again.
const POLL: Duration = Duration::from_secs(1);

/// The rounding of the field a line for the shell is typed in.
const COMMAND_RADIUS: Pixels = px(12.);

/// A shell's screen.
pub(super) struct TerminalScreen {
    machine: Entity<Machine>,
    project: RemoteProjectInfo,
    terminal: Terminal,
    output: Output,
    /// The connection the shell was last read through, which what is typed
    /// and the close go through.
    seen: Option<Session>,
    /// Why the shell couldn't be read, or what was asked of it failed.
    error: Option<String>,
    /// Keeps the output scrolled to its end.
    scroll: ScrollHandle,
    /// Whether new lines came since the output was last scrolled to its end.
    to_end: bool,
    /// What reads the shell, at once and every [`POLL`] after, while the screen shows.
    polling: Option<Task<()>>,
    /// The line to type in the shell.
    command: Entity<InputState>,
    /// The line, or the close, on its way.
    sending: Option<Task<()>>,
    _enter: Subscription,
    _keyboard: Followed,
}

impl EventEmitter<Ask> for TerminalScreen {}

impl PhoneScreen for TerminalScreen {
    fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        match visible {
            true if self.polling.is_none() => self.poll(cx),
            true => {}
            false => self.polling = None,
        }
    }
}

impl TerminalScreen {
    /// `terminal`, a shell of `project` of `machine`.
    pub(super) fn new(machine: Entity<Machine>, project: RemoteProjectInfo, terminal: Terminal, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let command = cx.new(|cx| InputState::new(window, cx).placeholder("Type a command"));
        let enter = cx.subscribe_in(&command, window, |this, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.send(window, cx);
            }
        });
        let keyboard = keyboard::follow(&command, Field::Line, window, cx);
        Self {
            machine,
            project,
            terminal,
            output: Output::default(),
            seen: None,
            error: None,
            scroll: ScrollHandle::new(),
            to_end: false,
            polling: None,
            command,
            sending: None,
            _enter: enter,
            _keyboard: keyboard,
        }
    }

    /// Read the shell now and every [`POLL`] after, each read once the one before has ended.
    fn poll(&mut self, cx: &mut Context<Self>) {
        self.polling = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(reading) = this.update(cx, |screen, cx| screen.read(cx)) else {
                    return;
                };
                reading.await;
                cx.background_executor().timer(POLL).await;
            }
        }));
    }

    /// Read the shell's last lines, unless it is gone from the project's shells.
    fn read(&self, cx: &mut Context<Self>) -> Task<()> {
        let (path, id) = (self.project.path.clone(), self.terminal.id.clone());
        let reading = self.machine.read(cx).with_session(move |session| async move {
            let open = |shells: Vec<Terminal>| shells.iter().any(|shell| shell.id == id);
            if !open(tools::shells(session.clone(), path.clone()).await?) {
                return Ok((None, session));
            }
            // The shell may close between the two reads (`exit`): then it is
            // gone, not in error.
            let output = match tools::terminal_output(session.clone(), path.clone(), id.clone()).await {
                Ok(output) => Some(output),
                Err(_) if !open(tools::shells(session.clone(), path).await?) => None,
                Err(err) => return Err(err),
            };
            Ok((output, session))
        });
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| this.read_done(read, cx));
        })
    }

    /// A read ended with `read`: the shell's lines, or that it is closed.
    fn read_done(&mut self, read: Result<(Option<Output>, Session)>, cx: &mut Context<Self>) {
        match read {
            Ok((Some(output), session)) => {
                self.to_end |= output != self.output;
                self.output = output;
                self.seen = Some(session);
                self.error = None;
            }
            Ok((None, _)) => {
                self.polling = None;
                cx.emit(Ask::Back);
            }
            Err(err) => self.error = Some(format!("{err:#}")),
        }
        cx.notify();
    }

    /// Type the line written under the shell in it, then Enter, through the
    /// connection it was read through; then read it again.
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(seen), None) = (self.seen.clone(), &self.sending) else {
            return;
        };
        let text = self.command.read(cx).value().to_string();
        self.command.update(cx, |command, cx| command.set_value("", window, cx));
        let (path, id) = (self.project.path.clone(), self.terminal.id.clone());
        let sending = self.machine.read(cx).change(&seen, move |session| tools::send_input(session, path, id, text));
        self.after(sending, cx);
    }

    /// Close the shell there; the read after it takes the screen back.
    fn close(&mut self, cx: &mut Context<Self>) {
        let (Some(seen), None) = (self.seen.clone(), &self.sending) else {
            return;
        };
        let (path, id) = (self.project.path.clone(), self.terminal.id.clone());
        let closing = self.machine.read(cx).change(&seen, move |session| tools::close_terminal(session, path, id));
        self.after(closing, cx);
    }

    /// Wait for `asked`, then read the shell again, saying why it failed if it did.
    fn after(&mut self, asked: impl Future<Output = Result<()>> + 'static, cx: &mut Context<Self>) {
        self.error = None;
        self.sending = Some(cx.spawn(async move |this, cx| {
            let done = asked.await;
            let _ = this.update(cx, |this, cx| {
                this.sending = None;
                this.error = done.err().map(|err| format!("{err:#}"));
                this.poll(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The field a line for the shell is typed in, and its button that sends it.
    fn command_line(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let field = h_flex()
            .id("terminal-input")
            .flex_1()
            .min_w_0()
            .h(p.touch)
            .px_3()
            .items_center()
            .rounded(COMMAND_RADIUS)
            .bg(p.elevated)
            .font_family(p.mono.clone())
            .child(Input::new(&self.command).appearance(false))
            .test_support();
        let send = ui::header_button("send-input", IconName::ArrowUp, p).disabled(self.sending.is_some()).on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        h_flex().flex_none().px(p.gutter).py_2().gap_2().items_center().child(field).child(send).into_any_element()
    }
}

impl Render for TerminalScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        if std::mem::take(&mut self.to_end) {
            cx.on_next_frame(window, |this, _, _| this.scroll.scroll_to_bottom());
        }
        let close = ui::header_button("close-terminal", IconName::Close, &p).disabled(self.seen.is_none() || self.sending.is_some()).on_click(cx.listener(|this, _, _, cx| this.close(cx)));
        let header = ui::header(Some(ui::back(cx)), self.terminal.title.clone(), Some(close.into_any_element()), &p);
        let output = div()
            .id("terminal-output")
            .flex_1()
            .min_h_0()
            .px(p.gutter)
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.scroll)
            .font_family(p.mono.clone())
            .text_size(p.mono_size)
            .child(self.output.text.clone());
        let error = self.error.clone().map(|error| ui::note(error, p.danger, &p));
        let command = match self.seen {
            Some(_) => self.command_line(&p, cx),
            None => ui::note("Loading…", p.muted_foreground, &p).into_any_element(),
        };
        v_flex().size_full().child(header).child(output).children(error).child(command)
    }
}
