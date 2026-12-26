//! The artifacts code-code's agents publish with its `publish_artifact` MCP tool: the
//! card a publish shows in the thread, and the thread's artifacts, which its header
//! lists. Opening one asks the program showing the chat to open it in the browser
//! ([`crate::store::StoreEvent::OpenArtifact`]).

pub(crate) use agent_chat_model::artifacts::{Published, ReplyImage, of_thread, published, reply_images, work_items};
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use loft_protocol::{Item, ThreadId};

use crate::store::AppStore;
use crate::theme::Palette;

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
