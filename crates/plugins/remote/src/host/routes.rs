//! What goes through the machine besides requests: the lists it says again as they
//! change, the tunnels to the machines it added, and the chats with its agent-chat host.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use code_code_core::chat::ChatLink;
use code_code_core::events::{Event, Question};
use code_code_core::plugin::remote::{Connection, LoadRefresh, RemoteProjectInfo};
use code_code_core::runtime;
use code_code_remote_protocol::calls::{self, Call, Wait};
use code_code_remote_protocol::{self as protocol, Request, Response};
use serde_json::Value;
use smol::channel::{Receiver, Sender};

use super::{Host, Then, TunnelRoute};
use crate::connect::Ending;
use crate::transport::Incoming;

/// Where a list the machine sends each time it changes goes, while the connection
/// follows it.
pub(super) struct Followed<T>(RefCell<Option<Sender<T>>>);

impl<T> Followed<T> {
    pub(super) fn new() -> Self {
        Self(RefCell::new(None))
    }

    /// Send the list to `to` from now on; `false` when the connection follows it already.
    fn start(&self, to: &Sender<T>) -> bool {
        if self.0.borrow().is_some() {
            return false;
        }
        *self.0.borrow_mut() = Some(to.clone());
        true
    }

    fn stop(&self) {
        self.0.borrow_mut().take();
    }

    /// The machine sent `list`: it goes where the list is followed, if it is.
    pub(super) fn heard(&self, list: T) {
        if let Some(to) = self.0.borrow().as_ref() {
            let _ = to.try_send(list);
        }
    }
}

impl Host {
    /// Send the machine's list of projects to `to` now and each time it changes,
    /// unless this connection follows it already.
    pub(crate) fn follow_projects(&self, to: &Sender<Vec<RemoteProjectInfo>>) {
        self.follow(&self.projects, to, calls::watch_projects());
    }

    /// Stop following the machine's list of projects.
    pub(crate) fn unfollow_projects(&self) {
        self.projects.stop();
    }

    /// Send the names of the machines added there to `to` now and each time they
    /// change, unless this connection follows them already.
    pub(crate) fn follow_machines(&self, to: &Sender<Vec<String>>) {
        self.follow(&self.machines, to, calls::watch_machines());
    }

    /// Stop following the machines added there.
    pub(crate) fn unfollow_machines(&self) {
        self.machines.stop();
    }

    /// Say to `to` when the machine removes this one from those that connect to it.
    pub(crate) fn follow_removals(&self, to: &Sender<()>) {
        self.removals.start(to);
    }

    /// Have the machine say who connects to it from now on, unless it was asked already; one
    /// whose code-code is too old to say refuses.
    pub(crate) fn watch_callers(self: &Rc<Self>) {
        if self.watches_callers.replace(true) {
            return;
        }
        let host = self.clone();
        runtime::spawn(async move {
            let _ = host.call(calls::watch_callers()).await;
        })
        .detach();
    }

    /// Have the machine say whether it is a test machine from now on, unless it was asked
    /// already; one whose code-code is too old to say refuses.
    pub(crate) fn watch_test_machine(self: &Rc<Self>) {
        if self.watches_test_machine.replace(true) {
            return;
        }
        let host = self.clone();
        runtime::spawn(async move {
            let _ = host.call(calls::watch_test_machine()).await;
        })
        .detach();
    }

    /// Have the machine say how busy it is from now on, unless it was asked already; one
    /// whose code-code is too old to say is not asked.
    pub(crate) fn watch_load(self: &Rc<Self>) {
        if !self.watches_load.replace(true) {
            self.ask_load();
        }
    }

    /// The user asks the machine to measure itself again.
    pub(crate) fn refresh_load(self: &Rc<Self>) {
        self.load_refresh.set(Some(LoadRefresh::start()));
        self.events.emit(Event::MachineLoadChanged);
        self.ask_load();
    }

    /// The machine measured itself: the refresh the user asked for, if any, ends once it
    /// showed for long enough.
    pub(super) fn end_load_refresh(&self) {
        let Some(mut refresh) = self.load_refresh.get() else {
            return;
        };
        let left = refresh.answer();
        self.load_refresh.set(Some(refresh));
        if left.is_zero() {
            return;
        }
        let events = self.events.clone();
        runtime::spawn(async move {
            runtime::sleep(left).await;
            events.emit(Event::MachineLoadChanged);
        })
        .detach();
    }

    /// Have the machine say how busy it is now, and from now on.
    fn ask_load(self: &Rc<Self>) {
        let host = self.clone();
        runtime::spawn(async move {
            let _ = host.call(calls::watch_load()).await;
        })
        .detach();
    }

    /// Send the list `followed` holds to `to` now, as `watch` answers it, and each time
    /// it changes; unless this connection follows it already.
    fn follow<T: 'static>(&self, followed: &Followed<T>, to: &Sender<T>, watch: Call<T>) {
        if !followed.start(to) {
            return;
        }
        let (request, read) = watch.split();
        let answer = self.request(request);
        let to = to.clone();
        runtime::spawn(async move {
            if let Ok(list) = Self::ask(answer).await.and_then(read) {
                let _ = to.try_send(list);
            }
        })
        .detach();
    }

    /// Open a tunnel to the code-code of `machine`, added there: what it says goes by
    /// `route`, what comes from `outgoing` goes to it, and `opened` takes the tunnel's id.
    pub(super) fn open_tunnel(self: &Rc<Self>, machine: &str, route: TunnelRoute, outgoing: Receiver<Value>, opened: Rc<Cell<Option<u64>>>) {
        if let Some(reason) = self.ended_because() {
            let _ = route.to.try_send(Incoming::Ended(Ending::because(reason)));
            return;
        }
        let answer = self.request_then(Request::OpenTunnel { machine: machine.to_string(), hello: protocol::hello(&self.own) }, Then::OpenTunnel(route));
        let through = Rc::downgrade(self);
        let opened = Rc::downgrade(&opened);
        runtime::spawn(async move {
            let Ok(Response::Tunnel { tunnel }) = Self::ask(answer).await else {
                return;
            };
            let Some(link) = opened.upgrade() else {
                if let Some(through) = through.upgrade() {
                    through.close_tunnel(tunnel);
                }
                return;
            };
            link.set(Some(tunnel));
            while let Ok(message) = outgoing.recv().await {
                let Some(through) = through.upgrade() else {
                    break;
                };
                if !through.tunnels.borrow().contains_key(&tunnel) {
                    break;
                }
                through.send_message(protocol::tunnel(tunnel, message));
            }
        })
        .detach();
    }

    /// The client is done with tunnel `tunnel` through this machine: nothing comes
    /// through it from now on, and the machine closes it.
    pub(crate) fn close_tunnel(&self, tunnel: u64) {
        if self.tunnels.borrow_mut().remove(&tunnel).is_some() {
            self.send_message(protocol::close_tunnel(tunnel));
        }
    }

    /// A connection to the agent-chat host there, which starts it when none runs. It
    /// ends when the connection to the machine does, or when its sender is dropped.
    pub(crate) async fn open_chat(self: &Rc<Self>) -> anyhow::Result<ChatLink> {
        let (link, ours) = ChatLink::pair();
        // A reconnect can land on an SSH link that still looks online. Opening
        // the stream is acknowledged before the chat daemon handshake.
        let timeout = if self.connection() == Connection::Online {
            Duration::from_secs(5)
        } else {
            Wait::Slow.patience()
        };
        let answer = self.request_then(Request::OpenChat, Then::OpenChat(ours));
        let Response::Chat { .. } = self.ask_within(answer, timeout).await? else {
            anyhow::bail!("Unexpected answer to opening a chat");
        };
        Ok(link)
    }

    /// The response owns the route even if the opener was cancelled before
    /// receiving it. In that case the sender is already gone and we close at once.
    pub(super) fn route_chat(self: &Rc<Self>, chat: u64, ours: ChatLink) {
        self.chats.borrow_mut().insert(chat, ours.send);
        let host = Rc::downgrade(self);
        runtime::spawn(async move {
            while let Ok(frame) = ours.receive.recv().await {
                let Some(host) = host.upgrade() else {
                    return;
                };
                if !host.chats.borrow().contains_key(&chat) {
                    return;
                }
                host.send_message(protocol::chat(chat, frame));
            }
            if let Some(host) = host.upgrade() && host.chats.borrow_mut().remove(&chat).is_some() {
                host.send_message(protocol::close_chat(chat));
            }
        })
        .detach();
    }

    /// The other machine answered the opening of a tunnel whose messages go by `route`.
    pub(super) fn on_tunnel_opened(&self, route: TunnelRoute, result: &Result<Response, String>) {
        match result {
            Ok(Response::Tunnel { tunnel }) => {
                self.tunnels.borrow_mut().insert(*tunnel, route);
            }
            Ok(_) => {
                let _ = route.to.try_send(Incoming::Ended(Ending::because("unexpected answer")));
            }
            Err(error) => {
                let _ = route.to.try_send(Incoming::Ended(Ending::because(error.clone())));
            }
        }
    }

    /// `ssh` asks `prompt` there to reach the machine at the other end of `tunnel`: this
    /// machine's user is asked, as for a machine added here, and the answer goes there.
    pub(super) fn on_tunnel_asks(self: &Rc<Self>, tunnel: u64, prompt: String, secret: bool) {
        let asked_for = self.tunnels.borrow().get(&tunnel).map(|route| (route.machine.clone(), route.declined.clone()));
        let Some((machine, declined)) = asked_for else {
            return;
        };
        let (question, answered) = Question::new(format!("ssh {machine}"), prompt, secret);
        self.events.emit(Event::Ask(question));
        let through = Rc::downgrade(self);
        runtime::spawn(async move {
            let answer = answered.recv().await.ok().flatten();
            if answer.is_none() {
                declined.set(true);
            }
            if let Some(through) = through.upgrade() && through.tunnels.borrow().contains_key(&tunnel) {
                through.send_message(protocol::answer_tunnel(tunnel, answer));
            }
        })
        .detach();
    }
}
