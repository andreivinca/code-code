//! The editor area: the document tabs in the title bar, the document shown
//! under them, and the start page when none is open. Closing a tab with unsaved
//! changes asks first.

use code_code_core::workspace::{Command, Document, Reply, TabList};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::Diff;
use gpui_kit::component::input::Editor;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableMask;
use gpui_kit::component::{ActiveTheme as _, Icon, InteractiveElementExt as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::WorkspaceView;
use super::actions::{OpenFile, OpenProjectFile};
use super::editors::DocView;
use crate::theme;
use crate::ui::icons;
use crate::ui::prompts::{self, SaveChoice};
use crate::ui::tabs::{self, TabColors};

impl WorkspaceView {
    pub(super) fn render_editor_area(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let active = self.model.read().docs().active().map(Document::id);
        let Some((id, doc)) = active.and_then(|id| Some((id, self.editors.get(id)?))) else {
            return self.render_start_page(cx).into_any_element();
        };
        div()
            .size_full()
            .bg(theme.background)
            .map(|el| match &doc.view {
                DocView::Editor(editor) => {
                    // Before the editor sees the press: in the breakpoint column it must not move the caret.
                    let gutter = cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        if event.button == MouseButton::Left && this.click_gutter(id, event.position, window, cx) {
                            cx.stop_propagation();
                        }
                    });
                    el.key_context("DocumentEditor").capture_any_mouse_down(gutter).child(Editor::new(editor).bordered(false).h(relative(1.)))
                }
                DocView::Diff(state) => el.child(Diff::new(state).size_full()),
            })
            .into_any_element()
    }

    /// Open documents, shown in the title bar as browser-style tabs (see `tabs`).
    pub(super) fn render_doc_tabs(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let workspace = self.model.read();
        let docs = workspace.docs();
        let active_ix = docs.active_index()?;
        let colors = TabColors::new(cx);
        let here = self.model.location().is_none();
        let tabs: Vec<_> = docs.iter().enumerate().map(|(ix, doc)| {
            let is_active = ix == active_ix;
            let group: SharedString = format!("doc-tab-{ix}").into();
            let weak = cx.weak_entity();
            let close = if doc.is_dirty() {
                tabs::dirty_close_button(("close-tab", ix), group.clone(), is_active, colors)
            } else {
                tabs::close_button(("close-tab", ix), group.clone(), is_active, colors)
            }
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.close_doc(ix, window, cx);
            }));
            let menu_weak = weak.clone();
            tabs::tab(("doc-tab", ix), group, is_active, colors)
                .occlude()
                .child({
                    let (icon, color) = icons::file_icon(&doc.title);
                    Icon::new(icon).xsmall().text_color(color)
                })
                .child(div().max_w(px(220.)).truncate().child(doc.title.clone()))
                .when_some(disambiguation(docs, ix), |el, hint| {
                    el.child(div().text_xs().text_color(colors.muted).max_w(px(160.)).truncate().child(hint))
                })
                .when(doc.is_diff(), |el| el.child(div().text_xs().text_color(rgb(theme::MODIFIED)).child("changes")))
                .child(close)
                .on_click(cx.listener(move |this, _, window, cx| this.send(Command::ActivateDocument { ix, focus: true }, window, cx)))
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, window, cx| this.close_doc(ix, window, cx)),
                )
                .context_menu(move |menu, _, _| {
                    let (w1, w2, w3, w4) = (menu_weak.clone(), menu_weak.clone(), menu_weak.clone(), menu_weak.clone());
                    let menu = menu
                        .item(PopupMenuItem::new("Close").on_click(move |_, window, cx| {
                            let _ = w1.update(cx, |this, cx| this.close_doc(ix, window, cx));
                        }))
                        .item(PopupMenuItem::new("Close All But This").on_click(move |_, window, cx| {
                            let _ = w2.update(cx, |this, cx| this.send(Command::CloseOthers { ix }, window, cx));
                        }))
                        .separator()
                        .item(PopupMenuItem::new("Copy Full Path").on_click(move |_, _, cx| {
                            if let Some(path) = w3.read_with(cx, |this, _| this.document_path(ix)).ok().flatten() {
                                cx.write_to_clipboard(ClipboardItem::new_string(path.display().to_string()));
                            }
                        }));
                    // The folder of a remote project's file is on another machine.
                    match here {
                        true => menu.item(PopupMenuItem::new("Open Containing Folder").on_click(move |_, _, cx| {
                            if let Some(path) = w4.read_with(cx, |this, _| this.document_path(ix)).ok().flatten() {
                                cx.reveal_path(&path);
                            }
                        })),
                        false => menu,
                    }
                })
        }).collect();
        Some(
            h_flex()
                .relative()
                .size_full()
                .min_w_0()
                .overflow_hidden()
                .child(
                    tabs::strip("doc-tabs")
                        .flex_1()
                        .min_w_0()
                        .lock_scroll_axis()
                        .track_scroll(&self.doc_tabs_scroll)
                        .children(tabs),
                )
                .child(ScrollableMask::vertical_wheel(&self.doc_tabs_scroll))
                .into_any_element(),
        )
    }

    /// The path of the document in tab `ix`.
    fn document_path(&self, ix: usize) -> Option<std::path::PathBuf> {
        self.model.read().docs().get(ix).map(|d| d.path.clone())
    }

    /// Close the tab at `ix`, asking first when it has unsaved changes.
    pub(super) fn close_doc(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, dirty, title)) = self.model.read().docs().get(ix).map(|doc| (doc.id(), doc.is_dirty(), doc.title.clone())) else {
            return;
        };
        if !dirty {
            self.send(Command::CloseDocument { ix }, window, cx);
            return;
        }
        let answer = prompts::ask_to_save(&format!("Save changes to {title}?"), "Save", window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // Tabs may have closed or moved while the question was open.
                let Some(ix) = this.model.read().docs().position(|doc| doc.id() == id) else {
                    return;
                };
                match choice {
                    SaveChoice::Save => this.send_then(Command::SaveDocument { ix }, window, cx, move |this, reply, window, cx| {
                        let saved = matches!(reply, Reply::Saved(true));
                        let ix = this.model.read().docs().position(|doc| doc.id() == id);
                        if let (true, Some(ix)) = (saved, ix) {
                            this.send(Command::CloseDocument { ix }, window, cx);
                        }
                    }),
                    SaveChoice::Discard => this.send(Command::CloseDocument { ix }, window, cx),
                    SaveChoice::Cancel => {}
                }
            });
        })
        .detach();
    }

    fn render_start_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let has_project = self.model.read().project_info().is_some();
        v_flex()
            .size_full()
            .p_8()
            .gap_4()
            .bg(theme.background)
            .child(div().text_2xl().font_weight(FontWeight::SEMIBOLD).child(if has_project { "No document open" } else { "code-code" }))
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child(if has_project { "Open a file from the Explorer." } else { "Open a project, or add a project or folder with + in the Projects panel." }),
            )
            .child(
                h_flex()
                    .gap_2()
                    .children(self.open_commands.first().map(|&label| {
                        Button::new("open-project-file").label(label).primary().on_click(|_, window, cx| window.dispatch_action(Box::new(OpenProjectFile), cx))
                    }))
                    .child(Button::new("open-file").label("Open File...").outline().on_click(|_, window, cx| window.dispatch_action(Box::new(OpenFile), cx))),
            )
    }
}

/// For tabs sharing a file name (e.g. several `Program.cs`), the parent folder that tells them apart.
fn disambiguation(docs: &TabList<Document>, ix: usize) -> Option<String> {
    let doc = &docs[ix];
    let duplicate = docs.iter().enumerate().any(|(i, d)| i != ix && d.title.eq_ignore_ascii_case(&doc.title) && d.path != doc.path);
    if !duplicate {
        return None;
    }
    doc.path.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned())
}
