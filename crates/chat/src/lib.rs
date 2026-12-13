//! The chat with coding agents, as code-code's frontends use it: agent-chat's
//! client, on a tokio runtime of its own ([`runtime`]), reaching the host of any
//! machine through the engine's [`ChatLink`](code_code_core::chat::ChatLink)s
//! ([`link`]), and what agents do with a project's chat over MCP ([`threads`],
//! [`control`]).

pub mod control;
pub mod link;
pub mod runtime;
pub mod threads;
