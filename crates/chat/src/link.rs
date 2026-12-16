//! The engine's [`ChatLink`]s as agent-chat's client takes them: a byte stream of
//! the host's length-prefixed frames, and a [`Link`] that asks the engine for a new
//! connection each time the client connects.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use agent_chat_connect::{Link, Linked, Stream, Where};
use bytes::Bytes;
use code_code_core::Ide;
use code_code_core::chat::ChatLink;
use code_code_core::runtime::{self, Model};
use futures::{SinkExt, StreamExt as _};
use smol::channel::{Sender, bounded, unbounded};
use tokio_util::codec::{FramedRead, FramedWrite, LengthDelimitedCodec};

/// The largest frame, as the host's own clients take them.
const MAX_FRAME: usize = 256 * 1024 * 1024;

/// How many bytes wait in the stream between the client and the link.
const BUFFER: usize = 256 * 1024;

/// Opens the engine's chat links for agent-chat's client, which asks from the chat's
/// runtime: each request goes to a task on the engine's thread.
#[derive(Clone)]
pub struct Opener {
    requests: Sender<OpenRequest>,
}

/// A request for a connection to the host of `machine` (this machine's for `None`).
struct OpenRequest {
    machine: Option<String>,
    /// Where the connection goes, or why there is none.
    reply: Sender<anyhow::Result<ChatLink>>,
}

impl Opener {
    /// Open links with `ide`, on the engine's thread, for as long as it lives.
    pub fn new(ide: &Model<Ide>) -> Self {
        let (requests, incoming) = unbounded::<OpenRequest>();
        let ide = ide.downgrade();
        runtime::spawn(async move {
            while let Ok(OpenRequest { machine, reply }) = incoming.recv().await {
                let Some(ide) = ide.upgrade() else {
                    break;
                };
                let opening = ide.read().open_chat(machine.as_deref());
                runtime::spawn(async move {
                    let _ = reply.send(opening.await).await;
                })
                .detach();
            }
        })
        .detach();
        Self { requests }
    }

    /// Where agent-chat's client finds the host of `machine` (this machine's for `None`).
    pub fn place(&self, machine: Option<String>) -> Where {
        let link = EngineLink { machine: machine.clone(), requests: self.requests.clone() };
        Where::Linked { machine, id: None, link: Linked(Arc::new(link)) }
    }
}

/// The host of `machine`, as the engine reaches it.
struct EngineLink {
    machine: Option<String>,
    requests: Sender<OpenRequest>,
}

impl Link for EngineLink {
    fn open(&self) -> Pin<Box<dyn Future<Output = anyhow::Result<Stream>> + Send>> {
        let (machine, requests) = (self.machine.clone(), self.requests.clone());
        Box::pin(async move {
            let (reply, answer) = bounded(1);
            requests.send(OpenRequest { machine, reply }).await.map_err(|_| anyhow::anyhow!("code-code is closing"))?;
            let link = answer.recv().await.map_err(|_| anyhow::anyhow!("code-code is closing"))??;
            Ok(stream(link))
        })
    }
}

/// `link` as a byte stream of the host's frames, each one its length as four bytes,
/// big-endian, then its text. It ends when the client drops it or the link ends.
/// Spawns its work on the current tokio runtime.
pub fn stream(link: ChatLink) -> Stream {
    let ChatLink { send, receive } = link;
    let (client, ours) = tokio::io::duplex(BUFFER);
    let (from_client, to_client) = tokio::io::split(ours);
    let codec = || LengthDelimitedCodec::builder().max_frame_length(MAX_FRAME).new_codec();
    let mut frames_in = FramedRead::new(from_client, codec());
    tokio::spawn(async move {
        while let Some(Ok(frame)) = frames_in.next().await {
            let Ok(text) = String::from_utf8(frame.to_vec()) else {
                break;
            };
            if send.send(text).await.is_err() {
                break;
            }
        }
    });
    let mut frames_out = FramedWrite::new(to_client, codec());
    tokio::spawn(async move {
        while let Ok(text) = receive.recv().await {
            if frames_out.send(Bytes::from(text)).await.is_err() {
                return;
            }
        }
        // The link ended: the client reads the end of its stream, and hangs up.
        let _ = SinkExt::<Bytes>::close(&mut frames_out).await;
    });
    Box::new(client)
}
