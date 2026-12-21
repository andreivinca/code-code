//! The artifacts code-code's agents publish with its `publish_artifact` MCP tool: the
//! card a publish shows in the thread, and the thread's artifacts, which its header
//! lists. Opening one asks the program showing the chat to open it in the browser
//! ([`crate::store::StoreEvent::OpenArtifact`]).

use std::collections::HashSet;

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use loft_client::model::ThreadModel;
use loft_protocol::{Item, ItemBody, ItemId, ItemStatus, ThreadId, code_code_op};

use crate::store::AppStore;
use crate::theme::Palette;

/// An artifact a thread published, as its newest publish says.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Published {
    pub title: String,
    /// Its version then, when the tool said.
    pub version: Option<u64>,
    /// Its name, when the tool said: what tells two artifacts apart.
    name: Option<String>,
}

impl Published {
    /// What the publishes of one artifact share.
    pub(crate) fn key(&self) -> String {
        self.name.clone().unwrap_or_else(|| self.title.to_lowercase())
    }
}

/// What tool call `item` published, when it is code-code's `publish_artifact` and it
/// succeeded.
pub(crate) fn published(item: &Item) -> Option<Published> {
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
pub(crate) fn of_thread(model: &ThreadModel) -> Vec<Published> {
    let mut artifacts: Vec<Published> = Vec::new();
    for published in work_items(model).into_iter().rev().filter_map(published) {
        if !artifacts.iter().any(|known| known.key() == published.key()) {
            artifacts.push(published);
        }
    }
    artifacts
}

/// The items `model`'s work is among, in order: the work of the turns not loaded yet
/// (their outline's), then the items loaded, each item once.
pub(crate) fn work_items(model: &ThreadModel) -> Vec<&Item> {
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

/// The card of `published`, published in `thread_id`: its title and version, opened in
/// the browser on a click when the program showing the chat `opens` artifacts.
pub(crate) fn card(store: &Entity<AppStore>, thread_id: &ThreadId, item: &Item, published: Published, opens: bool, p: &Palette) -> AnyElement {
    let store = store.clone();
    let (thread_id, title) = (thread_id.clone(), published.title.clone());
    h_flex()
        .id(SharedString::from(format!("artifact-{}", item.id)))
        .gap_3()
        .items_center()
        .px_3()
        .py_2()
        .rounded(px(10.))
        .border_1()
        .border_color(p.border)
        .when(opens, |d| d.cursor_pointer().hover(|d| d.bg(p.hover)))
        .child(Icon::new(IconName::LayoutDashboard).small().text_color(p.accent))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).text_color(p.foreground).truncate().child(published.title))
                .child(div().text_xs().text_color(p.muted_foreground).child(match published.version {
                    Some(version) => format!("Artifact · version {version}"),
                    None => "Artifact".to_string(),
                })),
        )
        .when(opens, |d| {
            d.child(
                h_flex()
                    .flex_none()
                    .gap_1()
                    .items_center()
                    .text_xs()
                    .text_color(p.accent)
                    .child("Open in browser")
                    .child(Icon::new(IconName::ExternalLink).xsmall()),
            )
            .on_click(move |_, _, cx| {
                let (thread_id, title) = (thread_id.clone(), title.clone());
                store.update(cx, |store, cx| store.open_artifact(thread_id, title, cx));
            })
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use loft_client::model::ThreadModel;
    use loft_protocol::{Item, ItemBody, ItemId, ItemStatus, Snapshot, Thread, ThreadId, ToolKind, TurnOutline};

    use super::{answer_of, of_thread, work_items};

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
        item(ordinal, ItemBody::UserMessage { text: "Go on".into(), attachments: Vec::new() })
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
