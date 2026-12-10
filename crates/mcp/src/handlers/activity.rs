//! What happens in the projects, for agents that wait for it, and what the user
//! has in front of them.

use code_code_core::Ide;
use code_code_core::paths::same_path;
use code_code_core::runtime::Model;
use serde_json::{Value, json};

use super::{resolve, timeout, wait_until};
use crate::ToolArgs;
use crate::reports;

/// Wait until something happens in a project (or has, since `since`), and report it.
pub(super) async fn wait_for_events(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let (project, activity) = {
        let ide = ide.read();
        let ix = ide.project_index(args.text("project"))?;
        (ide.projects()[ix].path().to_path_buf(), ide.activity().clone())
    };
    let wanted = match args.value("events") {
        None => Vec::new(),
        Some(events) => serde_json::from_value::<Vec<String>>(events.clone())
            .map_err(|_| anyhow::anyhow!("`events` must be an array of event names"))?,
    };
    let since = args.number("since").unwrap_or_else(|| activity.read().next_seq());
    let matching = || -> Vec<Value> {
        activity
            .read()
            .since(since)
            .filter(|happening| happening.project.as_ref().is_none_or(|path| same_path(path, &project)))
            .filter(|happening| wanted.is_empty() || wanted.iter().any(|name| name == reports::happening_name(&happening.what)))
            .map(reports::happening_json)
            .collect()
    };
    let mut events = Vec::new();
    wait_until(timeout(args, 60), || {
        events = matching();
        !events.is_empty()
    })
    .await;
    let activity = activity.read();
    Ok(json!({ "events": events, "next": activity.next_seq(), "missed_some": since < activity.oldest_seq() }))
}

pub(super) fn get_editor_context(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let mut context = reports::editor_context_json(&workspace.read());
    context["next_event"] = json!(ide.read().activity().read().next_seq());
    Ok(context)
}
