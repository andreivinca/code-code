//! A chat through this machine: a client's connection to the agent-chat host here,
//! whose frames travel inside the client's connection.

use code_code_core::chat::{self, ChatLink};
use code_code_core::runtime;
use code_code_remote_protocol as protocol;
use serde_json::Value;
use smol::channel::Sender;

/// A chat a client opened with the agent-chat host here. The host's connection ends
/// with it.
pub(super) struct Chat {
    /// Where what the client says to the host goes.
    to_host: Sender<String>,
}

impl Chat {
    /// Connect to the agent-chat host here, starting it when none runs; what it says
    /// goes to `client` as what came through chat `id`.
    pub(super) fn open(id: u64, client: Sender<Value>) -> anyhow::Result<Self> {
        let ChatLink { send, receive } = chat::open_here()?;
        runtime::spawn(async move {
            while let Ok(frame) = receive.recv().await {
                if client.try_send(protocol::chat_frame(id, frame)).is_err() {
                    return;
                }
            }
            let _ = client.try_send(protocol::chat_ended(id));
        })
        .detach();
        Ok(Self { to_host: send })
    }

    /// Say `frame`, the client's, to the host.
    pub(super) fn say(&self, frame: String) {
        let _ = self.to_host.try_send(frame);
    }
}
