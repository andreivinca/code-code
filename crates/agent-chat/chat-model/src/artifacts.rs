//! The artifacts code-code's agents publish with its `publish_artifact` MCP tool, and what
//! else a thread's work leaves besides its conversation.

use std::collections::HashSet;

use loft_client::model::ThreadModel;
use loft_protocol::{Item, ItemBody, ItemId, ItemStatus, code_code_op, image_file, markdown_images};

/// An artifact a thread published, as its newest publish says.
#[derive(Debug, Clone, PartialEq)]
pub struct Published {
    pub title: String,
    /// Its version then, when the tool said.
    pub version: Option<u64>,
    /// Its name, when the tool said: what tells two artifacts apart.
    name: Option<String>,
}

impl Published {
    /// What the publishes of one artifact share.
    pub fn key(&self) -> String {
        self.name.clone().unwrap_or_else(|| self.title.to_lowercase())
    }
}

/// What tool call `item` published, when it is code-code's `publish_artifact` and it
/// succeeded.
pub fn published(item: &Item) -> Option<Published> {
    let ItemBody::ToolCall { tool, title, input, output, is_error, .. } = &item.body else {
        return None;
    };
    if code_code_op(tool, title) != Some("publish_artifact") || *is_error || item.status != ItemStatus::Completed {
        return None;
    }
    let title = input.get("title")?.as_str()?.trim().to_string();
    let answer = output.as_deref().and_then(answer_of);
    let version = answer.as_ref().and_then(|answer| answer.get("version")?.as_u64());
    let name = answer.as_ref().and_then(|answer| Some(answer.get("name")?.as_str()?.to_string()));
    Some(Published { title, version, name })
}

/// The artifacts `model`'s thread published, its subagents' too, newest first, each
/// once, as its newest publish says.
pub fn of_thread(model: &ThreadModel) -> Vec<Published> {
    let mut artifacts: Vec<Published> = Vec::new();
    for published in work_items(model).into_iter().rev().filter_map(published) {
        if !artifacts.iter().any(|known| known.key() == published.key()) {
            artifacts.push(published);
        }
    }
    artifacts
}

/// An image of a file that a reply of a thread's agent shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyImage {
    /// The reply that showed it last.
    pub item: ItemId,
    /// What the reply says it shows, else its file's name.
    pub title: String,
    /// Its file, on the machine the agent runs on; when relative, to the folder the thread
    /// works in.
    pub path: String,
}

/// The images the replies of `model`'s agent show, newest first, each file once. Neither
/// the user's own images nor those the agent only looked at are among them.
pub fn reply_images(model: &ThreadModel) -> Vec<ReplyImage> {
    let mut images: Vec<ReplyImage> = Vec::new();
    for item in work_items(model).into_iter().rev().filter(|item| item.parent_id.is_none()) {
        let ItemBody::AssistantMessage { text } = &item.body else {
            continue;
        };
        for image in markdown_images(text).into_iter().rev() {
            let Some(path) = image_file(image.src).filter(|path| images.iter().all(|known| known.path != *path)) else {
                continue;
            };
            let title = match image.alt.trim() {
                "" => path.rsplit(['/', '\\']).next().unwrap_or(path),
                alt => alt,
            };
            images.push(ReplyImage { item: item.id.clone(), title: title.to_string(), path: path.to_string() });
        }
    }
    images
}

/// The items `model`'s work is among, in order: the work of the turns not loaded yet
/// (their outline's), then the items loaded, each item once.
pub fn work_items(model: &ThreadModel) -> Vec<&Item> {
    let loaded: HashSet<&ItemId> = model.items.iter().map(|item| &item.id).collect();
    let outlined = model.not_loaded().flat_map(|turn| &turn.work).filter(|item| !loaded.contains(&item.id));
    outlined.chain(&model.items).collect()
}

/// The JSON a tool answered with `output`: as it is, or as the text of its first block.
fn answer_of(output: &str) -> Option<serde_json::Value> {
    let value: serde_json::Value = serde_json::from_str(output.trim()).ok()?;
    match value {
        serde_json::Value::Array(blocks) => serde_json::from_str(blocks.first()?.get("text")?.as_str()?).ok(),
        answer => Some(answer),
    }
}

#[cfg(test)]
mod tests {
    use loft_client::model::ThreadModel;
    use loft_protocol::{Item, ItemBody, ItemId, ItemStatus, Snapshot, Thread, ThreadId, ToolKind, TurnOutline};

    use super::{answer_of, of_thread, reply_images, work_items};

    #[test]
    fn the_answer_is_read_bare_or_from_its_text_block() {
        assert_eq!(answer_of(r#"{"version": 2}"#).unwrap()["version"], 2);
        assert_eq!(answer_of(r#"[{"type":"text","text":"{\"version\": 3}"}]"#).unwrap()["version"], 3);
        assert!(answer_of("not json").is_none());
    }

    /// A long thread's artifacts are also those its turns not loaded yet published,
    /// which their outline carries.
    #[test]
    fn a_long_thread_lists_what_its_turns_not_loaded_published() {
        let earlier = TurnOutline { message: message(1), reply: String::new(), work: vec![publish(2, "Plan")] };
        let model = model(vec![earlier], vec![message(10), publish(11, "Report")]);
        let titles: Vec<String> = of_thread(&model).into_iter().map(|artifact| artifact.title).collect();
        assert_eq!(titles, ["Report", "Plan"]);
    }

    /// A subagent of a turn not loaded yet that an event brought since counts once, as
    /// the event says.
    #[test]
    fn work_that_came_since_its_outline_counts_once_as_it_came() {
        let mut subagent = item(2, ItemBody::ToolCall {
            tool: "Agent".into(),
            tool_kind: ToolKind::Subagent,
            title: "Review the plan".into(),
            input: serde_json::json!({}),
            output: None,
            is_error: false,
            images: Vec::new(),
        });
        subagent.status = ItemStatus::InProgress;
        let mut finished = subagent.clone();
        finished.status = ItemStatus::Completed;
        let earlier = TurnOutline { message: message(1), reply: String::new(), work: vec![subagent] };
        let model = model(vec![earlier], vec![finished.clone(), message(10)]);
        let work: Vec<&Item> = work_items(&model).into_iter().filter(|item| item.id == finished.id).collect();
        assert_eq!(work, [&finished]);
    }

    /// The images are those of the agent's replies, a long thread's earlier ones too, and
    /// not those the user sent.
    #[test]
    fn a_thread_lists_the_images_its_agent_s_replies_show() {
        let mut asked = message(10);
        asked.body = ItemBody::UserMessage { text: "Like ![mine](/tmp/mine.png)".into(), attachments: Vec::new(), message_id: None };
        let mut nested = reply(11, "![Step](/tmp/step.png)");
        nested.parent_id = Some(ItemId("2".into()));
        let first = reply(2, "![First](/tmp/a.png) ![](/tmp/shots/b.png)");
        let last = reply(12, "![Again](/tmp/a.png) ![Web](https://x.dev/c.png)");
        let earlier = TurnOutline { message: message(1), reply: String::new(), work: vec![first.clone()] };
        let model = model(vec![earlier], vec![asked, nested, last.clone()]);
        let images: Vec<(String, String, ItemId)> = reply_images(&model).into_iter().map(|image| (image.title, image.path, image.item)).collect();
        assert_eq!(images, [
            ("Again".to_string(), "/tmp/a.png".to_string(), last.id),
            ("b.png".to_string(), "/tmp/shots/b.png".to_string(), first.id),
        ]);
    }

    fn reply(ordinal: u64, text: &str) -> Item {
        item(ordinal, ItemBody::AssistantMessage { text: text.into() })
    }

    fn model(outline: Vec<TurnOutline>, items: Vec<Item>) -> ThreadModel {
        let thread: Thread = serde_json::from_value(serde_json::json!({
            "id": "t", "project_id": "p", "title": "t", "harness": "claude", "cwd": "/src",
            "model": null, "permission_mode": null, "native_session_id": null,
            "status": "idle", "created_at_ms": 0, "updated_at_ms": 0,
        }))
        .unwrap();
        let snapshot =
            Snapshot::Thread { seq: 0, thread, turns: Vec::new(), items, requests: Vec::new(), queue: Vec::new(), older: true, outline };
        ThreadModel::from_snapshot(snapshot).unwrap()
    }

    fn message(ordinal: u64) -> Item {
        item(ordinal, ItemBody::UserMessage { text: "Go on".into(), attachments: Vec::new(), message_id: None })
    }

    fn publish(ordinal: u64, title: &str) -> Item {
        item(ordinal, ItemBody::ToolCall {
            tool: "mcp__code-code__publish_artifact".into(),
            tool_kind: ToolKind::Mcp,
            title: "Publish".into(),
            input: serde_json::json!({ "title": title }),
            output: Some(r#"{"version": 1}"#.into()),
            is_error: false,
            images: Vec::new(),
        })
    }

    fn item(ordinal: u64, body: ItemBody) -> Item {
        Item {
            id: ItemId::new(),
            thread_id: ThreadId("t".into()),
            turn_id: None,
            ordinal,
            status: ItemStatus::Completed,
            body,
            updated_at_ms: 0,
            parent_id: None,
            started_at_ms: None,
        }
    }
}
