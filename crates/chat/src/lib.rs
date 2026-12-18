//! The chat with coding agents, as code-code's frontends use it: agent-chat's
//! client, on a tokio runtime of its own ([`runtime`]), reaching the host of any
//! machine through the engine's [`ChatLink`](code_code_core::chat::ChatLink)s
//! ([`link`]), and what agents do with a project's chat over MCP ([`threads`],
//! [`control`]). [`bindings`] reads where a thread's agent works, as its host keeps
//! it, and makes a project's threads bound to the workspace its plugin offered;
//! [`branches`] switches the branch of the folder a thread works in.

pub mod bindings;
pub mod branches;
pub mod control;
pub mod link;
pub mod runtime;
pub mod threads;
