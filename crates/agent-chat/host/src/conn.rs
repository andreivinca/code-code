// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf:
// crates/loftd/src/conn.rs, and changed: local clients only, and only the
// workspace and thread topics (no web sessions, pages, devices or terminals).

//! One client connection: handshake, requests, subscriptions.
//!
//! Clients come over the local socket (length-prefixed frames, a client
//! that may do everything), directly or through `agent-chat-host bridge`.

use agent_chat_core::{BusMsg, Core, Waits};
use bytes::Bytes;
use futures::stream::SplitSink;
use futures::{SinkExt as _, Stream, StreamExt as _};
use loft_protocol::{
    ClientMsg, ErrorBody, ErrorCode, MAX_FRAME_LEN, PROTOCOL_VERSION, Request, Response, ServerMsg,
    Snapshot, Topic, Welcome,
};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{broadcast, mpsc, watch};
use tokio_util::codec::{Framed, LengthDelimitedCodec};

/// What every connection needs from the host.
#[derive(Clone)]
pub(crate) struct Hub {
    pub core: Arc<Core>,
    pub shutdown: watch::Sender<bool>,
}

pub(crate) fn codec() -> LengthDelimitedCodec {
    LengthDelimitedCodec::builder()
        .max_frame_length(MAX_FRAME_LEN)
        .new_codec()
}

/// A message for a client, as it goes on the wire.
pub(crate) enum Encoded {
    Ready(Vec<u8>),
    /// It doesn't serialize (a bug, logged): there is nothing to send.
    Skip,
    /// Too large to send, and not an answer that could say so instead. The
    /// connection has to end: the client would carry on without it, never
    /// knowing (a thread that stops updating, answers that never come).
    TooBig,
}

/// Serialize `msg` for a client. An answer too large to send becomes an
/// error answer, so the request that asked for it fails and nothing else.
pub(crate) fn encode(msg: &ServerMsg) -> Encoded {
    encode_within(msg, MAX_FRAME_LEN)
}

fn encode_within(msg: &ServerMsg, limit: usize) -> Encoded {
    let bytes = match serde_json::to_vec(msg) {
        Ok(bytes) => bytes,
        Err(err) => {
            tracing::error!(%err, kind = msg_kind(msg), "a message for a client doesn't serialize");
            return Encoded::Skip;
        }
    };
    if bytes.len() <= limit {
        return Encoded::Ready(bytes);
    }
    let len = bytes.len();
    match msg {
        ServerMsg::Response { id, .. } => {
            tracing::error!(len, "an answer is too large to send; it fails instead");
            let failed = ServerMsg::Response {
                id: *id,
                result: Err(ErrorBody::new(
                    ErrorCode::Internal,
                    format!(
                        "The answer is too large to send ({} MB).",
                        len.div_ceil(1024 * 1024)
                    ),
                )),
            };
            serde_json::to_vec(&failed).map_or(Encoded::Skip, Encoded::Ready)
        }
        other => {
            tracing::error!(
                len,
                kind = msg_kind(other),
                "a message is too large to send; closing the connection"
            );
            Encoded::TooBig
        }
    }
}

/// What kind of message this is, for logs.
fn msg_kind(msg: &ServerMsg) -> &'static str {
    match msg {
        ServerMsg::Welcome(_) => "welcome",
        ServerMsg::Response { .. } => "response",
        ServerMsg::Snapshot { .. } => "snapshot",
        ServerMsg::Event { .. } => "event",
        ServerMsg::Delta { .. } => "delta",
        ServerMsg::TerminalOutput { .. } => "terminal_output",
        ServerMsg::TerminalExited { .. } => "terminal_exited",
        ServerMsg::PageFrame { .. } => "page_frame",
        ServerMsg::PageState { .. } => "page_state",
        ServerMsg::PageClosed { .. } => "page_closed",
        ServerMsg::PageAction { .. } => "page_action",
        ServerMsg::PageDriven { .. } => "page_driven",
        ServerMsg::PageTabs { .. } => "page_tabs",
        ServerMsg::DeviceFrame { .. } => "device_frame",
        ServerMsg::DeviceState { .. } => "device_state",
        ServerMsg::DeviceList { .. } => "device_list",
        ServerMsg::DeviceDriven { .. } => "device_driven",
        ServerMsg::Fatal(_) => "fatal",
    }
}

/// Serve a client over `stream`: a local client on the daemon's socket
/// (`loft_client::local`), or one within this process ([`crate::Host::serve`]).
pub(crate) async fn serve<S>(stream: S, hub: Hub)
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let (mut sink, source): (SplitSink<_, Bytes>, _) = Framed::new(stream, codec()).split();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<ServerMsg>();

    let mut writer = tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            let bytes = match encode(&msg) {
                Encoded::Ready(bytes) => bytes,
                Encoded::Skip => continue,
                Encoded::TooBig => return,
            };
            if let Err(err) = sink.send(Bytes::from(bytes)).await {
                tracing::warn!(%err, "couldn't write to a client; closing its connection");
                return;
            }
        }
    });
    // A read error (oversized frame, reset) ends the connection.
    let frames = source
        .take_while(|frame| futures::future::ready(frame.is_ok()))
        .filter_map(|frame| futures::future::ready(frame.ok().map(|f| f.freeze())));
    tokio::select! {
        () = run(frames, out_tx, hub) => {
            let _ = (&mut writer).await;
        }
        // Nothing more reaches the client: end the connection rather than
        // keep it half alive (requests heard, never answered). Dropping the
        // handler drops its subscriptions and the socket, and the client
        // reconnects and catches up from fresh snapshots.
        _ = &mut writer => {}
    }
    tracing::debug!("client disconnected");
}

/// Undoes a connection's registrations however its task ends.
struct Registered {
    subs: HashMap<u64, tokio::task::AbortHandle>,
}

impl Drop for Registered {
    fn drop(&mut self) {
        for (_, task) in self.subs.drain() {
            task.abort();
        }
    }
}

/// Run one connection: `frames` are the client's messages (ending when it
/// goes away), `out_tx` takes ours. Returns when the client is gone.
pub(crate) async fn run<S>(mut frames: S, out_tx: mpsc::UnboundedSender<ServerMsg>, hub: Hub)
where
    S: Stream<Item = Bytes> + Unpin,
{
    let core = hub.core.clone();

    // Handshake.
    let hello = match frames.next().await {
        Some(frame) => serde_json::from_slice::<ClientMsg>(&frame).ok(),
        None => None,
    };
    match hello {
        Some(ClientMsg::Hello(h))
            if h.protocol_version == PROTOCOL_VERSION
                || h.protocol_version + 1 == PROTOCOL_VERSION =>
        {
            tracing::debug!(kind = ?h.client_kind, build = %h.client_build, "client connected");
            let _ = out_tx.send(ServerMsg::Welcome(Welcome {
                protocol_version: PROTOCOL_VERSION,
                daemon_build: crate::BUILD.into(),
                daemon_pid: std::process::id(),
                daemon_exe_mtime_ms: *crate::EXE_MTIME,
                remote: None,
            }));
        }
        Some(ClientMsg::Hello(h)) => {
            let _ = out_tx.send(ServerMsg::Fatal(ErrorBody::new(
                ErrorCode::IncompatibleVersion,
                format!(
                    "client protocol {} is not supported (host speaks {PROTOCOL_VERSION})",
                    h.protocol_version
                ),
            )));
            return;
        }
        _ => {
            let _ = out_tx.send(ServerMsg::Fatal(ErrorBody::new(
                ErrorCode::BadRequest,
                "expected hello",
            )));
            return;
        }
    }

    let mut registered = Registered {
        subs: HashMap::new(),
    };
    let mut waits = Waits::new(core.clone());

    while let Some(frame) = frames.next().await {
        let msg = match serde_json::from_slice::<ClientMsg>(&frame) {
            Ok(m) => m,
            Err(err) => {
                tracing::warn!(%err, "bad client frame");
                // A newer client asking for something this host predates:
                // answer instead of leaving the request hanging.
                if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&frame)
                    && v["type"] == "request"
                    && let Some(id) = v["id"].as_u64()
                {
                    let op = v["body"]["op"].as_str().unwrap_or("?");
                    let _ = out_tx.send(ServerMsg::Response {
                        id,
                        result: Err(ErrorBody::new(
                            ErrorCode::Unsupported,
                            format!(
                                "agent-chat-host {} doesn't understand `{op}`; it's older than the client.",
                                crate::BUILD
                            ),
                        )),
                    });
                }
                continue;
            }
        };
        match msg {
            ClientMsg::Hello(_) => {}
            // Keep rapid model picks and the next read in wire order.
            ClientMsg::Request { id, body: body @ (Request::GetSettings | Request::ChangeSetting { .. } | Request::SetThreadActive { .. }) } => {
                let result = handle_local(&hub, body).await;
                let _ = out_tx.send(ServerMsg::Response { id, result });
            }
            // It holds for this connection.
            ClientMsg::Request { id, body: Request::SetWaitedThreads { waits: said } } => {
                let result = waits.set(said).await;
                let _ = out_tx.send(ServerMsg::Response { id, result });
            }
            ClientMsg::Request { id, body } => {
                let hub = hub.clone();
                let out = out_tx.clone();
                tokio::spawn(async move {
                    let result = handle_local(&hub, body).await;
                    let _ = out.send(ServerMsg::Response { id, result });
                });
            }
            ClientMsg::Subscribe { sub_id, topic } => {
                if let Some(old) = registered.subs.remove(&sub_id) {
                    old.abort();
                }
                let task = tokio::spawn(forward(core.clone(), sub_id, topic, out_tx.clone()));
                registered.subs.insert(sub_id, task.abort_handle());
            }
            ClientMsg::Unsubscribe { sub_id } => {
                if let Some(task) = registered.subs.remove(&sub_id) {
                    task.abort();
                }
            }
            // The chat streams no pictures.
            ClientMsg::PageFrameAck { .. } => {}
        }
    }
}

/// A local client's request: the host's own (shutdown), else the core's.
async fn handle_local(hub: &Hub, body: Request) -> Result<Response, ErrorBody> {
    match body {
        // An upgrade waits for running turns; a user quit doesn't.
        Request::Shutdown {
            reason: loft_protocol::ShutdownReason::Upgrade,
        } if hub.core.is_busy() => Err(ErrorBody::new(
            ErrorCode::Conflict,
            "agents are running; the update applies once they're done",
        )),
        Request::Shutdown { reason } => {
            tracing::info!(?reason, "shutdown requested by client");
            let _ = hub.shutdown.send(true);
            Ok(Response::Ok)
        }
        other => hub.core.handle(other).await,
    }
}

/// Send a snapshot, then every later event/delta for the topic.
async fn forward(
    core: Arc<Core>,
    sub_id: u64,
    topic: Topic,
    out: mpsc::UnboundedSender<ServerMsg>,
) {
    loop {
        // Subscribe before snapshotting so nothing falls in between.
        let mut bus = core.subscribe();
        let snapshot = match core.snapshot(&topic) {
            Ok(s) => s,
            Err(err) => {
                let _ = out.send(ServerMsg::Fatal(err));
                return;
            }
        };
        let seq = match &snapshot {
            Snapshot::Workspace { seq, .. }
            | Snapshot::Thread { seq, .. }
            | Snapshot::Terminal { seq, .. }
            | Snapshot::Page { seq, .. }
            | Snapshot::Device { seq, .. } => *seq,
            Snapshot::Devices { .. } => 0,
        };
        if out.send(ServerMsg::Snapshot { sub_id, snapshot }).is_err() {
            return;
        }
        loop {
            match bus.recv().await {
                Ok(BusMsg::Event(env)) => {
                    if env.seq <= seq || !matches_topic(&topic, &env.event) {
                        continue;
                    }
                    let mut event = Arc::unwrap_or_clone(env);
                    if let loft_protocol::Event::ItemUpserted { item } = &mut event.event {
                        item.body.clip_output();
                    }
                    if out.send(ServerMsg::Event { sub_id, event }).is_err() {
                        return;
                    }
                }
                Ok(BusMsg::Delta(delta)) => {
                    if topic == Topic::Thread(delta.thread_id.clone())
                        && out.send(ServerMsg::Delta { sub_id, delta }).is_err()
                    {
                        return;
                    }
                }
                Ok(BusMsg::WriteFailed { thread_id, error }) => {
                    // Report the error over the existing error channel. Keep
                    // forwarding so the same subscription sees the retry.
                    if topic == Topic::Thread(thread_id) && out.send(ServerMsg::Fatal(error)).is_err() {
                        return;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    tracing::warn!(n, sub_id, "subscriber lagged; resending snapshot");
                    break;
                }
                Err(broadcast::error::RecvError::Closed) => return,
            }
        }
    }
}

fn matches_topic(topic: &Topic, event: &loft_protocol::Event) -> bool {
    match topic {
        Topic::Workspace => event.is_workspace_event(),
        Topic::Thread(id) => event.thread_id() == Some(id),
        Topic::Terminal(_) | Topic::Page(_) | Topic::Devices | Topic::Device(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use loft_protocol::{Delta, DeltaChannel, ItemId, ThreadId};

    fn decoded(encoded: Encoded) -> ServerMsg {
        match encoded {
            Encoded::Ready(bytes) => serde_json::from_slice(&bytes).unwrap(),
            Encoded::Skip => panic!("skipped"),
            Encoded::TooBig => panic!("too big"),
        }
    }

    /// An answer too large to send fails that request, and the connection
    /// carries on; anything else too large ends the connection, so the
    /// client reconnects instead of silently missing it.
    #[test]
    fn a_message_too_large_fails_its_request_or_ends_the_connection() {
        let big = "x".repeat(4096);
        let answer = ServerMsg::Response {
            id: 7,
            result: Ok(Response::Text { text: big.clone() }),
        };
        match decoded(encode_within(&answer, 1024)) {
            ServerMsg::Response {
                id: 7,
                result: Err(err),
            } => {
                assert!(err.message.contains("too large"), "{}", err.message);
            }
            other => panic!("expected an error answer, got {other:?}"),
        }
        // Within the limit it goes as it is.
        assert!(matches!(
            decoded(encode_within(&answer, 1 << 20)),
            ServerMsg::Response {
                id: 7,
                result: Ok(_)
            }
        ));

        let delta = ServerMsg::Delta {
            sub_id: 1,
            delta: Delta {
                thread_id: ThreadId::new(),
                item_id: ItemId::new(),
                channel: DeltaChannel::Text,
                offset: 0,
                text: big,
            },
        };
        assert!(matches!(encode_within(&delta, 1024), Encoded::TooBig));
    }
}
