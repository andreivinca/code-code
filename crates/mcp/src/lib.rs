//! MCP (Model Context Protocol) server, so coding agents can drive code-code: list projects,
//! build and read the errors, start/stop the startup projects, read terminal output, open files.
//!
//! The server speaks Streamable HTTP on `http://127.0.0.1:<port>/mcp` (JSON responses, no SSE).
//! `code-code --mcp-stdio` is a stdio bridge to it, for clients that launch MCP servers as commands.
//! Protocol messages are answered on the server thread; tool calls run on the engine's thread
//! (see `handlers`) and answer through `ToolCall::reply`. It works the same whether a window
//! shows the engine or nothing does.

mod bridge;
mod caller;
mod handlers;
mod layout;
mod pages;
mod protocol;
mod reports;
mod server;
mod tools;
mod window;

use std::net::{Ipv4Addr, TcpListener};
use std::rc::Rc;

use code_code_chat::{follow, test_runs};
use code_code_core::Ide;
use code_code_core::plugin::remote::AgentTools;
use code_code_core::runtime::{self, Model};
use smol::channel::unbounded;

pub use bridge::{post_edit_hook, print_context, stdio_bridge};
pub use layout::LayoutWindow;
pub use tools::ToolArgs;
pub use window::OPEN_IN_BROWSER;

pub(crate) use protocol::ToolCall;
pub(crate) use tools::{Tool, ToolId};

use caller::{Calling, Threads};
use protocol::{Request, Router};
use tools::{Feature, PluginTool};

/// Both ends of the loopback connection can run without a console on Windows.
/// Record only transport details, never requests, query text or results.
fn transport_failure(stage: &str, error: &std::io::Error) {
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    let Some(dir) = code_code_core::paths::config_dir() else {
        return;
    };
    let path = dir.join("mcp.log");
    if path.metadata().is_ok_and(|meta| meta.len() >= 1024 * 1024) {
        let _ = std::fs::rename(&path, dir.join("mcp.previous.log"));
    }
    if let Ok(mut log) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
        let _ = writeln!(log, "{now} pid={} {stage} {:?} os={:?}", std::process::id(), error.kind(), error.raw_os_error());
    }
}

/// The address agents connect to.
pub fn local_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/mcp")
}

/// Where the code-code serving MCP on `port` shows the user the artifact `name` of chat
/// thread `thread`: one of its own machine's, or of `machine`, which it fetches from there.
pub fn artifact_url(port: u16, machine: Option<&str>, thread: &str, name: &str) -> String {
    match machine {
        Some(machine) => format!("http://127.0.0.1:{port}/artifacts/@{}/{thread}/{name}", pages::path_segment(machine)),
        None => format!("http://127.0.0.1:{port}/artifacts/{thread}/{name}"),
    }
}

/// Serve MCP on localhost; tool calls run against `ide` on the engine's thread, each
/// as a task of its own so a call that waits (for a build, say) holds up no other.
/// The tools of the windows that show the engine run in the one attached to it, if any.
/// It listens on the port of `ide`'s settings, or on any free one when another program has
/// that: [`Ide::mcp_port`] says which. Fails when a code-code has it.
pub fn serve(ide: &Model<Ide>) -> anyhow::Result<()> {
    let listener = listen(ide.read().mcp_port())?;
    let port = listener.local_addr()?.port();
    let (calls, incoming) = unbounded::<Request>();
    let offered = Feature::offered(ide.read().plugins().capabilities());
    server::serve(listener, Router::new(calls, plugin_tools(ide), window::definitions(), offered))?;
    ide.update(|ide| ide.serves_mcp(port));
    follow::resume(ide);
    test_runs::resume(ide);
    let ide = ide.downgrade();
    let threads = Rc::new(Threads::of_host());
    runtime::spawn(async move {
        while let Ok(request) = incoming.recv().await {
            let Some(ide) = ide.upgrade() else {
                break;
            };
            let threads = threads.clone();
            match request {
                Request::Tool(call) => runtime::spawn(handlers::run(ide, threads, call)).detach(),
                Request::Caller { origin, reply } => runtime::spawn(async move {
                    let _ = reply.try_send(Calling::of(&ide, &threads, &origin).await.map_err(|error| format!("{error:#}")));
                })
                .detach(),
            }
        }
    })
    .detach();
    Ok(())
}

/// Listen on `port` of localhost, or on any free one when another program has it. A
/// code-code there is one that does not know of the core's seat
/// ([`CoreSeat`](code_code_core::core_seat::CoreSeat)), so it may run the same projects: that fails.
fn listen(port: u16) -> anyhow::Result<TcpListener> {
    match TcpListener::bind((Ipv4Addr::LOCALHOST, port)) {
        Ok(listener) => Ok(listener),
        Err(_) if bridge::is_code_code(port) => {
            anyhow::bail!("An older code-code runs on this machine, serving MCP on port {port}: end it first, or give this one another `mcp_port` in its state.json")
        }
        Err(_) => Ok(TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?),
    }
}

/// The tools as others call them on this machine's projects, for the remote
/// plugins that serve them ([`code_code_core::plugin::remote::RemotePlugin::serve`]).
pub fn agent_tools(ide: &Model<Ide>) -> Rc<dyn AgentTools> {
    Rc::new(handlers::RemoteCalls::new(ide, plugin_tools(ide)))
}

/// The tools the app's plugins add: the project plugins', then the remote plugins'.
fn plugin_tools(ide: &Model<Ide>) -> Vec<PluginTool> {
    let ide = ide.read();
    let projects = ide.plugins().agent_tools().into_iter().map(|(kind, definition)| PluginTool::project(kind, definition));
    let remotes = ide.plugins().remotes().iter().flat_map(|plugin| plugin.agent_tools().into_iter().map(|definition| PluginTool::remote(plugin.kind(), definition)));
    projects.chain(remotes).collect()
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use code_code_core::Ide;
    use code_code_core::plugin::Plugins;

    use super::{listen, serve};

    #[test]
    fn a_port_another_program_has_gives_way_to_a_free_one() {
        let other = TcpListener::bind("127.0.0.1:0").unwrap();
        let taken = other.local_addr().unwrap().port();
        drop(std::thread::spawn(move || other.incoming().for_each(drop)));
        assert_ne!(listen(taken).unwrap().local_addr().unwrap().port(), taken);
    }

    #[test]
    fn a_code_code_on_the_port_is_not_joined_by_another() {
        let first = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        first.read().state().borrow_mut().mcp_port = Some(port);
        serve(&first).unwrap();
        assert_eq!(first.read().mcp_port(), port);
        assert!(listen(port).is_err());
    }
}
