//! A chat with the agent-chat host on the other machine, as the chat's client
//! takes it: a byte stream of the host's frames, each its length as four
//! bytes, big-endian, then its text. The frames travel inside the session as
//! `Chat` and `ChatFrame` messages.

use anyhow::Result;
use bytes::Bytes;
use code_code_remote_protocol as protocol;
use futures::{SinkExt, StreamExt as _};
use tokio::io::DuplexStream;
use tokio_util::codec::{FramedRead, FramedWrite, LengthDelimitedCodec};

use crate::session::Session;

/// The largest frame, as the host's own clients take them.
const MAX_FRAME: usize = 256 * 1024 * 1024;

/// How many bytes wait in the stream between the chat's client and the session.
const BUFFER: usize = 256 * 1024;

impl Session {
    /// A new connection to the agent-chat host there, which is started when none
    /// runs, as a byte stream of its frames. It ends when the client drops it,
    /// the host hangs up or the session ends; the session lasts while it is open.
    pub async fn open_chat(&self) -> Result<DuplexStream> {
        let (claim, mut frames) = self.open_chat_route().await?;
        let chat = claim.chat();
        let (client, ours) = tokio::io::duplex(BUFFER);
        let (from_client, to_client) = tokio::io::split(ours);
        let codec = || LengthDelimitedCodec::builder().max_frame_length(MAX_FRAME).new_codec();
        let mut said = FramedRead::new(from_client, codec());
        let session = self.clone();
        tokio::spawn(async move {
            while let Some(Ok(frame)) = said.next().await {
                let Ok(frame) = String::from_utf8(frame.to_vec()) else {
                    break;
                };
                if session.send(protocol::chat(chat, frame)).await.is_err() {
                    break;
                }
            }
            session.close_chat(claim).await;
        });
        let mut heard = FramedWrite::new(to_client, codec());
        tokio::spawn(async move {
            while let Some(frame) = frames.next().await {
                if heard.send(Bytes::from(frame)).await.is_err() {
                    return;
                }
            }
            // The host hung up: the client reads the end of its stream.
            let _ = SinkExt::<Bytes>::close(&mut heard).await;
        });
        Ok(client)
    }
}
