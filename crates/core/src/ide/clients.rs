//! The clients connected to this engine: the code-codes of other machines, the phone, and
//! the UIs of this machine.

use super::Ide;
use crate::events::FrontendId;

/// A client connected to this engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectedClient {
    /// Who it is to the engine's workspaces.
    pub frontend: FrontendId,
    /// The computer or phone it runs on, as it says (`me@workpc`); `None` from a code-code
    /// too old to say.
    pub computer: Option<String>,
}

impl Ide {
    /// `client` is connected from now on, in place of what it said it was before.
    pub fn client_connected(&mut self, client: ConnectedClient) {
        self.client_gone(client.frontend);
        self.clients.push(client);
    }

    /// The connection of the client `frontend` ended.
    pub fn client_gone(&mut self, frontend: FrontendId) {
        self.clients.retain(|client| client.frontend != frontend);
    }

    /// The clients connected now, the first to connect first: one for each connection.
    pub fn clients(&self) -> &[ConnectedClient] {
        &self.clients
    }
}
