//! The chat with coding agents, as code-code's frontends use it: agent-chat's
//! client, on a tokio runtime of its own ([`runtime`]), reaching the host of any
//! machine through the engine's [`ChatLink`](code_code_core::chat::ChatLink)s
//! ([`link`]), and what agents do with a project's chat over MCP ([`threads`],
//! [`control`]). [`bindings`] reads where a thread's agent works, as its host keeps
//! it, and makes a project's threads bound to the workspace its plugin offered;
//! [`branches`] switches the branch of the folder a thread works in, and [`closing`] closes
//! a thread with everything it started. [`follow`] tells an agent that sent work to
//! another thread what came of it, as [`standing`] reads it, and [`test_runs`] one that ran
//! tests. [`kept`] is what the engine
//! remembers of a chat, and [`shown`] where the thread one shows works.

pub mod bindings;
pub mod branches;
pub mod changes;
pub mod closing;
pub mod control;
pub mod follow;
pub mod kept;
pub mod link;
pub mod runtime;
pub mod shown;
pub mod standing;
pub mod test_runs;
pub mod threads;
mod waiting;
