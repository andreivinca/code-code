//! The engine as a service of this machine: running it (`code-code serve`), and asking
//! after the one that runs (`code-code status`) or ending it (`code-code stop`).

use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context as _;
use code_code_core::core_seat::CoreSeat;
use code_code_core::events::Event;
use code_code_core::plugin::Plugins;
use code_code_core::{Ide, runtime};
use code_code_remote::Running;

/// How long the UIs attached get to hear that the engine ends.
const GOODBYE: Duration = Duration::from_millis(200);

/// How long the UI that started the engine gets to attach to it.
const ATTACHES_WITHIN: Duration = Duration::from_secs(30);

/// `code-code serve [path]`: the engine with no window, driven over MCP until Ctrl+C or
/// `code-code stop`.
/// It opens the same projects the desktop app would, and saves them the same way. One started
/// `for_ui` ends with the last UI attached, too.
pub fn serve(open: Option<PathBuf>, for_ui: bool, plugins: Plugins) -> anyhow::Result<()> {
    if let Some(running) = Running::find()? {
        anyhow::bail!("code-code {} runs on this machine already: see `code-code status`", running.welcome().peer.version);
    }
    let seat = CoreSeat::take()?.context("Another code-code runs on this machine, and takes no connections")?;
    runtime::block_on(async move {
        let ide = Ide::new(plugins);
        if for_ui {
            ide.update(|ide| ide.end_with_windows(ATTACHES_WITHIN));
        }
        code_code_mcp::serve(&ide)?;
        let (wanted, port) = (ide.read().state().borrow().mcp_port(), ide.read().mcp_port());
        if port != wanted {
            eprintln!("Another program has port {wanted}: agents set up with that address do not reach this code-code");
        }
        if let Err(error) = Ide::serve_remotes(&ide, code_code_mcp::agent_tools(&ide), &seat) {
            eprintln!("Other machines cannot reach this code-code's projects: {error:#}");
        }
        let events = ide.read().events().subscribe();
        if let Err(error) = ide.update(|ide| ide.restore(open)) {
            eprintln!("{error:#}");
        }
        eprintln!("code-code serves MCP on {}; Ctrl+C or `code-code stop` stops it", code_code_mcp::local_url(port));

        let (stop, stopped) = smol::channel::bounded::<()>(1);
        ctrlc::set_handler(move || {
            let _ = stop.try_send(());
        })?;
        let run = async {
            while let Ok(event) = events.recv().await {
                match event {
                    Event::OpenUrl(url) => eprintln!("An app is ready at {url}"),
                    Event::Error { title, message, .. } => eprintln!("{title}: {message}"),
                    Event::Ask(question) if ide.read().window_in_front().is_none() => {
                        eprintln!("{} asks \"{}\", which needs a window to answer", question.title, question.prompt.trim());
                        question.answer(None);
                    }
                    Event::StopRequested => break,
                    _ => {}
                }
            }
        };
        smol::future::or(async {
            let _ = stopped.recv().await;
        }, run)
        .await;
        runtime::sleep(GOODBYE).await;
        ide.update(Ide::shutdown);
        Ok(())
    })
}

/// `code-code status`: the code-code that runs on this machine, serving MCP on `port`, and
/// the projects it has open. Fails when none runs.
pub fn status(port: u16) -> anyhow::Result<()> {
    let mut running = found()?;
    let projects = running.projects()?;
    println!("code-code {} runs on {}", running.welcome().peer.version, running.welcome().computer);
    println!("MCP: {}", code_code_mcp::local_url(port));
    println!("Projects: {}", projects.len());
    let widest = projects.iter().map(|project| project.name.chars().count()).max().unwrap_or(0);
    for project in &projects {
        println!("  {:widest$}  {}", project.name, project.path.display());
    }
    Ok(())
}

/// `code-code stop`: end the code-code that runs on this machine, with every process of its
/// projects; with files unsaved only when `discard` says to throw them away.
pub fn stop(discard: bool) -> anyhow::Result<()> {
    found()?.stop(discard)?;
    println!("code-code stopped");
    Ok(())
}

/// The code-code that runs on this machine; fails when none does.
fn found() -> anyhow::Result<Running> {
    Running::find()?.ok_or_else(|| anyhow::anyhow!("No code-code runs on this machine"))
}
