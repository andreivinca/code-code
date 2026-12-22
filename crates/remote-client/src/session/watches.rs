//! What the other side shows as it changes, without a workspace attached: one
//! terminal's screen, and the places explicit jumps lead to.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

use anyhow::{Context as _, Result, bail};
use code_code_core::terminal::{TerminalScreen, TerminalSize};
use code_code_core::workspace::{Reply, TerminalAction};
use code_code_remote_protocol::calls::{Wait, unexpected};
use code_code_remote_protocol::screen::ScreenDelta;
use code_code_remote_protocol::{self as protocol, ClientMessage, PRIVATE_EDITORS, Request, Response, TERMINAL_WATCH};
use futures::StreamExt as _;
use tokio::sync::{mpsc, watch};

use super::{Outgoing, Session, lock};

/// A file with the one-based line and column a jump leads to.
type Place = (PathBuf, usize, usize);

/// A terminal's size and what it shows.
type Grid = (TerminalSize, TerminalScreen);

/// Where what the other side says for the open watches goes, by watch.
#[derive(Default)]
pub(super) struct Watches {
    navigation: HashMap<u64, watch::Sender<Option<Place>>>,
    pub(super) terminals: HashMap<u64, watch::Sender<Option<Grid>>>,
}

impl Watches {
    pub(super) fn navigated(&self, watch: u64, to: Place) {
        if let Some(sender) = self.navigation.get(&watch) {
            sender.send_replace(Some(to));
        }
    }

    /// Take what changed in the terminal of watch `watch`; `None` once it closed. Fails,
    /// saying why, when the change does not fit what the terminal showed.
    pub(super) fn heard_frame(&self, watch: u64, frame: Option<(TerminalSize, ScreenDelta)>) -> Result<(), String> {
        let Some(sender) = self.terminals.get(&watch) else {
            return Ok(());
        };
        let Some((size, delta)) = frame else {
            sender.send_replace(None);
            return Ok(());
        };
        let mut fits = true;
        sender.send_modify(|current| {
            let (grid, screen) = current.get_or_insert_with(|| (size, TerminalScreen::default()));
            *grid = size;
            fits = delta.lines == size.lines && delta.lines <= u16::MAX as usize && delta.apply(screen).is_ok();
        });
        match fits {
            true => Ok(()),
            false => Err("Invalid terminal update".to_owned()),
        }
    }

    /// The connection ended: every watch does.
    pub(super) fn clear(&mut self) {
        self.navigation.clear();
        self.terminals.clear();
    }
}

/// Only the latest requested source location matters if rendering falls behind.
pub struct NavigationWatch {
    pub(super) session: Session,
    id: u64,
    locations: watch::Receiver<Option<Place>>,
}

impl NavigationWatch {
    pub async fn next_location(&mut self) -> Option<Place> {
        self.locations.changed().await.ok()?;
        self.locations.borrow_and_update().clone()
    }
}

impl Drop for NavigationWatch {
    fn drop(&mut self) {
        lock(&self.session.inner.shared.routes).watches.navigation.remove(&self.id);
        let message = protocol::encode(&ClientMessage::UnwatchNavigation { watch: self.id }).expect("numeric watch id");
        if let Err(mpsc::error::TrySendError::Full(_)) = self.session.inner.outgoing.try_send(Outgoing::Message(message)) {
            self.session.inner.shared.end("The navigation connection stalled".into());
        }
    }
}

/// A live view of a single terminal. The reader applies every delta, so a
/// slow renderer can skip frames without losing changes or building a queue.
pub struct TerminalWatch {
    pub(super) session: Session,
    id: u64,
    frames: watch::Receiver<Option<Grid>>,
    input: mpsc::Sender<TerminalAction>,
    writing: tokio::task::JoinHandle<Result<()>>,
}

impl TerminalWatch {
    pub async fn next_frame(&mut self) -> Result<Option<Grid>> {
        tokio::select! {
            biased;
            frame = self.frames.changed() => {
                frame.context("The terminal connection ended")?;
                Ok(self.frames.borrow_and_update().clone())
            }
            result = &mut self.writing => {
                result??;
                bail!("The terminal input stream ended")
            }
        }
    }

    pub fn input(&self) -> mpsc::Sender<TerminalAction> {
        self.input.clone()
    }

    /// Keep input ordered, with several requests in flight to avoid waiting
    /// a network round trip between keystrokes.
    async fn write(session: Session, watch: u64, mut actions: mpsc::Receiver<TerminalAction>) -> Result<()> {
        let mut pending = futures::stream::FuturesOrdered::new();
        loop {
            tokio::select! {
                result = pending.next(), if !pending.is_empty() => {
                    match result.unwrap()? {
                        Response::Reply(Reply::Done) => {}
                        other => return Err(unexpected(&other)),
                    }
                }
                action = actions.recv(), if pending.len() < 8 => {
                    let Some(action) = action else {
                        return Ok(());
                    };
                    pending.push_back(session.request(Request::TerminalInput { watch, action }, Wait::Quick));
                }
            }
        }
    }
}

impl Drop for TerminalWatch {
    fn drop(&mut self) {
        self.writing.abort();
        lock(&self.session.inner.shared.routes).watches.terminals.remove(&self.id);
        // Use the ordinary FIFO so cancellation cannot overtake the watch.
        let message = protocol::encode(&ClientMessage::UnwatchTerminal { watch: self.id }).expect("numeric watch id");
        if let Err(mpsc::error::TrySendError::Full(_)) = self.session.inner.outgoing.try_send(Outgoing::Message(message)) {
            self.session.inner.shared.end("The terminal connection stalled".into());
        }
    }
}

impl Session {
    pub async fn watch_navigation(&self, path: PathBuf, thread: Option<(String, u64)>) -> Result<NavigationWatch> {
        self.welcome().peer.ensure(PRIVATE_EDITORS, "follow file navigation")?;
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, locations) = watch::channel(None);
        lock(&self.inner.shared.routes).watches.navigation.insert(id, sender);
        let view = NavigationWatch { session: self.clone(), id, locations };
        match self.request(Request::WatchNavigation { watch: id, path, thread }, Wait::Slow).await? {
            Response::Reply(Reply::Done) => Ok(view),
            other => Err(unexpected(&other)),
        }
    }

    pub async fn watch_terminal(&self, path: PathBuf, thread: Option<(String, u64)>, tab: String) -> Result<TerminalWatch> {
        self.welcome().peer.ensure(TERMINAL_WATCH, "show interactive terminals")?;
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, frames) = watch::channel(None);
        lock(&self.inner.shared.routes).watches.terminals.insert(id, sender);
        let (input, actions) = mpsc::channel(256);
        let writing = tokio::spawn(TerminalWatch::write(self.clone(), id, actions));
        let view = TerminalWatch { session: self.clone(), id, frames, input, writing };
        match self.request(Request::WatchTerminal { watch: id, path, thread, tab }, Wait::Slow).await? {
            Response::Reply(Reply::Done) => Ok(view),
            other => Err(unexpected(&other)),
        }
    }
}
