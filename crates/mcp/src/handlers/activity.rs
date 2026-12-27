//! What happens in the projects, for agents that wait for it, and what the user
//! has in front of them.

use code_code_chat::follow;
use code_code_core::Ide;
use code_code_core::runtime::Model;
use serde_json::{Value, json};

use super::{Target, timeout, wait_until};
use crate::ToolArgs;
use crate::reports;
use crate::tools::defaults;

/// Wait until something happens in the workspace a call acts in (or has, since `since`),
/// or it closes, and report it; for [`LEAD`](super::target::LEAD), what happens in no
/// workspace.
pub(super) async fn wait_for_events(ide: &Model<Ide>, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let watched = match target {
        Target::Lead => None,
        Target::Owner(_) | Target::Workspace(_) => Some(target.handle()?.id()),
    };
    let activity = ide.read().activity().clone();
    let wanted = match args.value("events") {
        None => Vec::new(),
        Some(events) => serde_json::from_value::<Vec<String>>(events.clone())
            .map_err(|_| anyhow::anyhow!("`events` must be an array of event names"))?,
    };
    if wanted.iter().any(|name| is_of_threads(name)) {
        follow::watch(ide, None);
    }
    let owner = target.owner().map(|owner| owner.path.clone());
    let since = args.number("since").unwrap_or_else(|| activity.read().next_seq());
    let matching = || -> Vec<Value> {
        activity
            .read()
            .since(since)
            .filter(|happening| match (happening.workspace, watched) {
                (None, _) => true,
                (Some(workspace), Some(watched)) => workspace == watched,
                (Some(_), None) => false,
            })
            .filter(|happening| {
                let name = reports::happening_name(&happening.what);
                let named = wanted.iter().any(|wanted| wanted == name);
                if is_of_threads(name) {
                    named && (owner.is_none() || happening.project == owner)
                } else {
                    named || wanted.is_empty()
                }
            })
            .map(reports::happening_json)
            .collect()
    };
    let closed = || watched.is_some_and(|watched| ide.read().owner_of(watched).is_none());
    let mut events = Vec::new();
    wait_until(timeout(args, defaults::EVENTS_TIMEOUT), || {
        events = matching();
        !events.is_empty() || closed()
    })
    .await;
    let activity = activity.read();
    Ok(json!({ "events": events, "next": activity.next_seq(), "missed_some": since < activity.oldest_seq(), "closed": closed() }))
}

/// Whether `name` is a happening of the chat's threads.
fn is_of_threads(name: &str) -> bool {
    reports::THREAD_HAPPENINGS.contains(&name)
}

pub(super) fn get_editor_context(ide: &Model<Ide>, target: &Target) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let mut context = reports::editor_context_json(&workspace.read());
    context["next_event"] = json!(ide.read().activity().read().next_seq());
    Ok(context)
}
