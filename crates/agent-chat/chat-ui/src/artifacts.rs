//! The artifacts code-code's agents publish with its `publish_artifact` MCP tool: the
//! card a publish shows in the thread, and the thread's artifacts, which its header
//! lists. Opening one asks the program showing the chat to open it in the browser
//! ([`crate::store::StoreEvent::OpenArtifact`]).

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use loft_client::model::ThreadModel;
use loft_protocol::{Item, ItemBody, ItemStatus, ThreadId};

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
    for published in model.items.iter().rev().filter_map(published) {
        if !artifacts.iter().any(|known| known.key() == published.key()) {
            artifacts.push(published);
        }
    }
    artifacts
}

/// The operation of a call of one of code-code's MCP tools, however the agent names it
/// (`mcp__code-code__publish_artifact`, `mcp_code-code_publish_artifact`).
fn code_code_op<'a>(tool: &'a str, title: &'a str) -> Option<&'a str> {
    if let Some((_, op)) = tool.split_once("code-code__") {
        return Some(op);
    }
    if let Some(op) = tool.strip_prefix("mcp_code-code_") {
        return Some(op);
    }
    (tool == "Other").then(|| title.strip_prefix("@code-code/")).flatten()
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
/// the browser on a click.
pub(crate) fn card(store: &Entity<AppStore>, thread_id: &ThreadId, item: &Item, published: Published, p: &Palette) -> AnyElement {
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
        .cursor_pointer()
        .hover(|d| d.bg(p.hover))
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
        .child(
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
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{answer_of, code_code_op};

    #[test]
    fn every_agent_names_code_codes_tools_its_own_way() {
        assert_eq!(code_code_op("mcp__code-code__publish_artifact", ""), Some("publish_artifact"));
        assert_eq!(code_code_op("mcp_code-code_publish_artifact", ""), Some("publish_artifact"));
        assert_eq!(code_code_op("Other", "@code-code/publish_artifact"), Some("publish_artifact"));
        assert_eq!(code_code_op("mcp__agentloft__spawn_thread", ""), None);
    }

    #[test]
    fn the_answer_is_read_bare_or_from_its_text_block() {
        assert_eq!(answer_of(r#"{"version": 2}"#).unwrap()["version"], 2);
        assert_eq!(answer_of(r#"[{"type":"text","text":"{\"version\": 3}"}]"#).unwrap()["version"], 3);
        assert!(answer_of("not json").is_none());
    }
}
