//! The problems the project's language server finds in the code as it is now,
//! without a build: what a change broke, with file and line.

use std::time::Instant;

use code_code_core::Ide;
use code_code_core::runtime::Model;
use code_code_core::workspace::Workspace;
use serde_json::Value;

use super::{path_and_workspace, resolve, timeout, wait_until};
use crate::ToolArgs;
use crate::reports;

/// The problems the language server finds now in a file, a folder or the whole
/// project, once it has caught up with the last changes (or the timeout passed:
/// then it answers with what the server told so far, and says so).
pub(super) async fn get_diagnostics(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let filter = reports::LiveFilter::named(args.text("severity").unwrap_or("problems"))?;
    let max_diagnostics = args.count("max_diagnostics").unwrap_or(100);
    let (scope, workspace) = match args.text("path") {
        Some(_) => {
            let (path, workspace) = path_and_workspace(ide, args)?;
            anyhow::ensure!(path.exists(), "No such file or folder: {}", path.display());
            (Some(path), workspace)
        }
        None => (None, resolve(ide, args)?),
    };
    let scope = scope.as_deref();
    let deadline = Instant::now() + timeout(args, 120);
    match scope.filter(|path| path.is_file()) {
        Some(file) => workspace.update(|w| w.start_language_server_for(file))?,
        None => workspace.update(Workspace::start_project_language_server)?,
    }
    wait_until(deadline.saturating_duration_since(Instant::now()), || {
        let workspace = workspace.read();
        workspace.language_server_settled() && !workspace.disk_changes_pending()
    })
    .await;
    let answers = workspace.update(|w| w.refresh_live_diagnostics(scope))?;
    let answered = answers.await;
    workspace.update(|w| w.live_diagnostics_answered(answered));
    let complete = wait_until(deadline.saturating_duration_since(Instant::now()), || workspace.read().live_diagnostics_settled(scope)).await;
    let workspace = workspace.read();
    Ok(reports::live_diagnostics_json(&workspace.live_diagnostics(scope), filter, max_diagnostics, complete, workspace.server_work()))
}
