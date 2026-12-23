//! The app: what it shows of the engine, and the loop that draws it and waits for what
//! happens next.

mod actions;
mod chats;
mod draw;
mod events;
mod forms;
mod keys;
mod pointer;
mod threads;

pub use actions::{Action, SearchOption};

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use agent_chat_tui::News;
use code_code_core::Ide;
use code_code_core::events::{Event, WorkspaceId};
use code_code_core::plugin::icons::KindLook;
use code_code_core::runtime::{self, Model, Task};
use code_code_core::workspace::{Command, Reply};
use code_code_tui_kit::theme::Colors;
use ratatui::crossterm::event::{self, Event as Input};
use ratatui::layout::Position;
use smol::channel::{Receiver, Sender, unbounded};

use crate::chats::Chats;
use crate::layout::{Layout, Panel};
use crate::overlays::{Overlay, Palette, Prompt, Toasts};
use crate::panels::ProjectsPanel;
use crate::screen::{self, Screen};
use crate::ui::Hits;
use crate::workspace::WorkspaceView;
use pointer::Drag;

/// The least time between two drawings: a terminal full of output draws no more often.
const FRAME: Duration = Duration::from_millis(16);

/// What is done with an answer.
pub type Then = Box<dyn FnOnce(&mut App)>;

/// What the app waits for.
pub enum Message {
    Input(Input),
    /// The terminal is gone (its window closed, the ssh connection ended).
    Closed,
    Engine(Event),
    /// The connection of a chat, by its number, brought something.
    Chat(u64, News),
    /// The last drawing left something to be done in another one.
    Redraw,
    /// An answer came; this is what to do with it.
    Then(Then),
}

pub struct App {
    ide: Model<Ide>,
    messages: Sender<Message>,
    incoming: Receiver<Message>,
    looks: Vec<KindLook>,
    /// What has the keyboard, unless something is open over the panels.
    focus: Panel,
    layout: Layout,
    hits: Hits,
    pointer: Position,
    drag: Option<Drag>,
    /// The last press, which tells a double click.
    last_press: Option<pointer::Press>,
    projects: ProjectsPanel,
    chats: Chats,
    /// Draws again when a chat that shows says so; dropped, it does not.
    wake: Option<Task<()>>,
    /// What the app shows of each workspace loaded.
    workspaces: HashMap<WorkspaceId, WorkspaceView>,
    /// The workspace shown.
    shown: Option<WorkspaceId>,
    /// The menu or palette open over the panels.
    overlay: Option<Overlay>,
    /// What the user is asked, the first one shown.
    prompts: VecDeque<Prompt>,
    toasts: Toasts,
    /// What was copied here last: a terminal cannot be asked for its clipboard.
    clipboard: String,
    quitting: bool,
    colors: Colors,
}

impl App {
    pub fn new(ide: Model<Ide>, looks: Vec<KindLook>, colors: Colors) -> Self {
        let (messages, incoming) = unbounded();
        let chats = Chats::new(ide.clone(), messages.clone());
        Self {
            ide,
            messages,
            incoming,
            looks,
            focus: Panel::Projects,
            layout: Layout::default(),
            hits: Hits::default(),
            pointer: Position::default(),
            drag: None,
            last_press: None,
            projects: ProjectsPanel::default(),
            chats,
            wake: None,
            workspaces: HashMap::new(),
            shown: None,
            overlay: None,
            prompts: VecDeque::new(),
            toasts: Toasts::default(),
            clipboard: String::new(),
            quitting: false,
            colors,
        }
    }

    /// Show `open`, else the project shown last, and go on until the user quits.
    pub async fn run(mut self, open: Option<PathBuf>, mut screen: Screen) -> anyhow::Result<()> {
        self.follow_engine();
        self.follow_input();
        let restored = self.ide.update(|ide| ide.restore(open));
        if let Err(error) = restored {
            self.toasts.show("Could not open the project", format!("{error:#}"));
        }
        self.sync();
        self.restore_thread();
        self.follow_chats();
        while !self.quitting {
            screen.terminal.draw(|frame| self.draw(frame))?;
            let drawn = Instant::now();
            // An empty chat starts a thread as it is drawn, which may ask for something.
            if self.follow_chats() || self.view().is_some_and(|view| view.documents.is_unfinished) {
                self.post(Message::Redraw);
            }
            self.wake_for_chats();
            let Ok(message) = self.incoming.recv().await else {
                break;
            };
            self.handle(message);
            if let Some(early) = FRAME.checked_sub(drawn.elapsed()) {
                runtime::sleep(early).await;
            }
            while let Ok(message) = self.incoming.try_recv() {
                self.handle(message);
            }
            self.follow_chats();
        }
        let quitting = self.ide.update(Ide::quit);
        quitting.await;
        Ok(())
    }

    /// Have the engine's events arrive among the app's messages.
    fn follow_engine(&self) {
        let (events, messages) = (self.ide.read().events().subscribe(), self.messages.clone());
        runtime::spawn(async move {
            while let Ok(event) = events.recv().await {
                if messages.send(Message::Engine(event)).await.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// Have what the user types and clicks arrive among the app's messages, until the
    /// terminal is gone.
    fn follow_input(&self) {
        let (inputs, messages) = (read_input(), self.messages.clone());
        runtime::spawn(async move {
            while let Ok(input) = inputs.recv().await {
                if messages.send(Message::Input(input)).await.is_err() {
                    return;
                }
            }
            let _ = messages.send(Message::Closed).await;
        })
        .detach();
    }

    /// Put `message` after those waiting. The app reads them, so there is always room.
    fn post(&self, message: Message) {
        let _ = self.messages.try_send(message);
    }

    fn handle(&mut self, message: Message) {
        match message {
            Message::Input(input) => self.on_input(input),
            Message::Closed => self.quitting = true,
            Message::Engine(event) => self.on_engine_event(event),
            Message::Chat(feed, news) => self.chats.take(feed, news),
            Message::Redraw => {}
            Message::Then(then) => then(self),
        }
    }

    fn on_input(&mut self, input: Input) {
        match input {
            Input::Key(key) if key.is_press() || key.is_repeat() => self.on_key(key),
            Input::Mouse(mouse) => self.on_mouse(mouse),
            Input::Paste(text) => self.on_paste(&text),
            _ => {}
        }
    }

    /// Run `then` with what `future` answers, once it does.
    pub fn after<T: 'static>(&self, future: impl Future<Output = T> + 'static, then: impl FnOnce(&mut App, T) + 'static) {
        let messages = self.messages.clone();
        runtime::spawn(async move {
            let answer = future.await;
            let then: Then = Box::new(move |app| then(app, answer));
            let _ = messages.send(Message::Then(then)).await;
        })
        .detach();
    }

    pub fn ide(&self) -> &Model<Ide> {
        &self.ide
    }

    /// The menu or palette open over the panels.
    pub fn overlay(&self) -> Option<&Overlay> {
        self.overlay.as_ref()
    }

    pub fn set_overlay(&mut self, overlay: Option<Overlay>) {
        self.overlay = overlay;
    }

    pub fn open_palette(&mut self, palette: Palette) {
        self.overlay = Some(Overlay::Palette(Box::new(palette)));
    }

    /// Show `message` under `title` until the user dismisses it.
    pub fn tell(&mut self, title: impl Into<String>, message: impl Into<String>) {
        self.toasts.show(title, message);
    }

    /// The view of the workspace shown.
    pub fn view(&mut self) -> Option<&mut WorkspaceView> {
        self.workspaces.get_mut(&self.shown?)
    }

    /// Pass `command` on to the workspace shown; a failure shows in the status bar.
    pub fn send(&mut self, command: Command) {
        self.send_then(command, |_, _| {});
    }

    /// Like [`Self::send`], then run `then` with the answer once it comes.
    pub fn send_then(&mut self, command: Command, then: impl FnOnce(&mut App, Reply) + 'static) {
        let Some(view) = self.view() else {
            return;
        };
        let answer = view.handle.send(command);
        let handle = view.handle.downgrade();
        self.after(answer, move |app, answer| match answer {
            Ok(reply) => then(app, reply),
            Err(error) => {
                if let Some(handle) = handle.upgrade() {
                    drop(handle.send(Command::SetStatus { status: format!("{error:#}") }));
                }
            }
        });
    }

    /// Put `text` on the clipboard.
    pub fn copy(&mut self, text: String) {
        if let Err(error) = screen::copy(&text) {
            self.toasts.show("Could not copy", error.to_string());
        }
        self.clipboard = text;
    }
}

/// Read what the user types and clicks on a thread of its own; it ends once the terminal
/// is gone.
fn read_input() -> Receiver<Input> {
    let (inputs, incoming) = unbounded();
    thread::spawn(move || {
        while let Ok(input) = event::read() {
            if inputs.send_blocking(input).is_err() {
                return;
            }
        }
    });
    incoming
}
