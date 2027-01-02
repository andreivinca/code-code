//! The editor area: the document tabs in the title bar, then the chats' subagents',
//! the document or subagent shown under them, and the start page when none is open. Closing a tab with unsaved
//! changes asks first.

use code_code_core::document;
use code_code_core::events::DocumentId;
use code_code_core::workspace::{Command, Document, Reply, SaveError, TabList, Unsaved};
use code_code_document_ui::Preview;
use code_code_touch_kit::{RoomyContextMenu as _, with_rem_size};
use code_code_view_ui::test_runs::test_icon;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::diff::Diff;
use gpui_kit::component::input::{Editor, Escape, Replace, Search};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::scroll::ScrollableMask;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, InteractiveElementExt as _, Sizable as _, h_flex, resizable_panel, v_flex, v_resizable};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::documents::{DocView, Picture};
use super::{TabKind, TabStrip, WorkspaceView, query_bar};
use crate::panels::find_bar::FindBar;
use crate::theme;
use crate::ui::prompts::{self, DiskChoice, SaveChoice};
use crate::ui::tabs::{self, TabColors};
use crate::ui::{icons, menus, sliding};

/// The key context of a document's editor, where the keys of the find bar and of code
/// navigation apply.
pub(super) const KEY_CONTEXT: &str = "DocumentEditor";

impl WorkspaceView {
    /// Whether the editor area (the open files and the terminal panel) is shown.
    pub(super) fn editor_area_visible(&self) -> bool {
        self.state.borrow().window.editor_area_visible()
    }

    /// Show the editor area, or hide it; saved with the next state write.
    pub(super) fn toggle_editor_area(&mut self, cx: &mut Context<Self>) {
        self.state.borrow_mut().window.toggle_editor_area();
        cx.notify();
    }

    /// Show the editor area when it is hidden, for a file or terminal it is to show, to
    /// hide it again once its last tab closes; saved with the next state write.
    pub(super) fn show_editor_area(&mut self, cx: &mut Context<Self>) {
        if self.state.borrow_mut().window.show_editor_area_for_tabs() {
            cx.notify();
        }
    }

    /// Note whether the workspace has document or subagent tabs open, and hide the
    /// editor area again when the last one of the workspace shown closed, and the area
    /// showed only for its tabs.
    pub(super) fn track_open_tabs(&mut self, cx: &mut Context<Self>) {
        let has_tabs = !self.model.read().docs().is_empty() || !self.agent_tabs.is_empty();
        let had_tabs = std::mem::replace(&mut self.had_tabs, has_tabs);
        if self.shown && had_tabs && !has_tabs && self.state.borrow_mut().window.hide_editor_area_left_empty() {
            cx.notify();
        }
    }

    pub(super) fn render_editor_area(&self, cx: &mut Context<Self>) -> AnyElement {
        let background = cx.theme().background;
        if let Some(agent) = self.render_shown_agent() {
            return div().size_full().bg(background).child(agent).into_any_element();
        }
        let active = self.model.read().docs().active().map(Document::id);
        let Some((id, doc)) = active.and_then(|id| Some((id, self.editors.get(id)?))) else {
            return self.render_empty(cx).into_any_element();
        };
        let query_bar = self.render_query_bar(id, cx).filter(|_| self.runs_document(id));
        let path = self.model.read().document(id).map(|d| d.path.clone()).unwrap_or_default();
        let header = match doc.file_view() {
            Some(shown) => Some(self.render_file_view_header(id, shown, cx)),
            None if document::is_web_page(&path) => Some(self.render_web_page_header(path.clone(), cx)),
            None => None,
        };
        if let Some(preview) = doc.shown_preview() {
            let rendered = match preview {
                Preview::Markdown(state) => self.render_markdown_preview(&path, state, cx),
                Preview::Svg(picture) => div().flex_1().min_h_0().child(self.render_picture(&path, &Picture::Shown(picture.clone()), cx)).into_any_element(),
            };
            return v_flex().size_full().bg(background).children(header).child(rendered).into_any_element();
        }
        let shown = div()
            .size_full()
            .bg(background)
            .map(|el| match &doc.view {
                DocView::Editor(editor) => {
                    // Before the editor sees the press: in the breakpoint column it must not move the caret.
                    let gutter = cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        if event.button == MouseButton::Left && this.click_gutter(id, event.position, window, cx) {
                            cx.stop_propagation();
                        }
                    });
                    let find_bar = doc.find_bar.clone();
                    let code_lens = self.render_code_lens(id, editor, cx);
                    let key_context = match query_bar.is_some() {
                        true => format!("{KEY_CONTEXT} {}", query_bar::KEY_CONTEXT),
                        false => KEY_CONTEXT.to_string(),
                    };
                    find_bar_actions(el.key_context(key_context.as_str()).capture_any_mouse_down(gutter), find_bar.clone())
                        .when(query_bar.is_some(), |el| el.on_action(cx.listener(Self::on_execute_query)))
                        .child(
                            v_flex().size_full().children(header).children(query_bar).children(find_bar).child(
                                div()
                                    .relative()
                                    .flex_1()
                                    .min_h_0()
                                    .child(Editor::new(editor).bordered(false).size_full())
                                    .children(code_lens),
                            ),
                        )
                }
                DocView::Diff(state) => {
                    let find_bar = doc.find_bar.clone();
                    let highlights = find_bar.as_ref().map(|bar| bar.read(cx).diff_highlights(cx)).unwrap_or_default();
                    let diff = Diff::new(state).span_highlights(highlights).size_full().border_0();
                    find_bar_actions(el.key_context(KEY_CONTEXT), find_bar.clone()).child(
                        v_flex().size_full().children(find_bar).child(div().flex_1().min_h_0().child(with_rem_size(theme::DIFF_REM_SIZE, diff))),
                    )
                }
                DocView::View(target) => el.children(self.plugin_views.at(*target)),
                DocView::Image(picture) => el.child(self.render_picture(&path, picture, cx)),
                DocView::TestOutput(output) => {
                    let find_bar = doc.find_bar.clone();
                    find_bar_actions(el.key_context(KEY_CONTEXT), find_bar.clone()).child(v_flex().size_full().children(find_bar).child(div().flex_1().min_h_0().child(self.render_output(id, output, cx))))
                }
                DocView::Test => {
                    let report = self.model.read().document(id).and_then(Document::test).cloned();
                    el.children(report.map(|report| self.render_test(&report, cx)))
                }
            })
            .into_any_element();
        match self.render_query_results(id, cx) {
            Some(results) => self.split_off_results(shown, results),
            None => shown,
        }
    }

    /// The document `shown` over the `results` of its run, the line between them dragged
    /// to resize them; their height is remembered.
    fn split_off_results(&self, shown: AnyElement, results: AnyElement) -> AnyElement {
        let height = self.state.borrow().window.results_height.map_or(px(240.), px);
        v_resizable("query-results")
            .on_resize(self.remember_size(|state, height| state.window.results_height = Some(height)))
            .child(resizable_panel().child(shown))
            .child(resizable_panel().size(height).child(results))
            .into_any_element()
    }

    /// Open documents, then the subagents shown, in the title bar as browser-style tabs
    /// (see `tabs`); `None` when there are neither.
    pub(super) fn render_doc_tabs(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let colors = TabColors::new(cx);
        let agent_tabs = self.render_agent_tabs(colors, cx);
        let workspace = self.model.read();
        let docs = workspace.docs();
        if docs.is_empty() && agent_tabs.is_empty() {
            return None;
        }
        let active_ix = docs.active_index().filter(|_| self.shown_agent.is_none());
        let strip = TabStrip { workspace: self.model.id(), kind: TabKind::Documents };
        let here = self.model.location().is_none();
        let tabs: Vec<_> = docs.iter().enumerate().map(|(ix, doc)| {
            let id = doc.id();
            let is_active = Some(ix) == active_ix;
            let group: SharedString = format!("doc-tab-{ix}").into();
            let weak = cx.weak_entity();
            let close = if doc.is_dirty() {
                tabs::dirty_close_button(("close-tab", ix), group.clone(), is_active, colors)
            } else {
                tabs::close_button(("close-tab", ix), group.clone(), is_active, colors)
            }
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.close_doc(id, window, cx);
            }));
            let (menu_weak, move_weak) = (weak.clone(), weak.clone());
            let move_tab = move |from: usize, to: usize, window: &mut Window, cx: &mut App| {
                let _ = move_weak.update(cx, |this, cx| this.send(Command::MoveDocument { from, to }, window, cx));
            };
            let title = doc.title.clone();
            let tab = tabs::tab(("doc-tab", ix), group, is_active, colors)
                .occlude()
                .child({
                    let (icon, color) = match doc.test() {
                        Some(test) => test_icon(test.ending.as_ref().map(|ending| ending.outcome), cx),
                        None if doc.test_output().is_some() => (AssetIcon::FlaskConical, colors.muted),
                        None => icons::file_icon(&doc.title),
                    };
                    Icon::new(icon).xsmall().text_color(color)
                })
                .child(div().max_w(px(220.)).truncate().child(doc.title.clone()))
                .when_some(disambiguation(docs, ix), |el, hint| {
                    el.child(div().text_xs().text_color(colors.muted).max_w(px(160.)).truncate().child(hint))
                })
                .when(doc.is_diff(), |el| el.child(div().text_xs().text_color(rgb(theme::MODIFIED)).child("changes")))
                .child(close)
                .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.leave_agent_tab(cx);
                    this.send(Command::ActivateDocument { ix, focus: true }, window, cx);
                }))
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, window, cx| this.close_doc(id, window, cx)),
                );
            let tab = tabs::reorderable(tab, strip, ix, is_active, colors, move_tab, cx)
                .roomy_context_menu(move |menu, _, _| {
                    let (w1, w2, w3) = (menu_weak.clone(), menu_weak.clone(), menu_weak.clone());
                    let menu = menu
                        .item(PopupMenuItem::new("Close").on_click(move |_, window, cx| {
                            let _ = w1.update(cx, |this, cx| this.close_doc(id, window, cx));
                        }))
                        .item(PopupMenuItem::new("Close All But This").on_click(move |_, window, cx| {
                            let _ = w2.update(cx, |this, cx| this.send(Command::CloseOthers { id }, window, cx));
                        }));
                    let path = move |cx: &App| w3.read_with(cx, |this, _| this.document_path(ix)).ok().flatten();
                    // The folder of a remote project's file is on another machine.
                    menus::path_items(menu, path, here)
                });
            sliding::lifted(tab, &strip, ix, cx)
        }).collect();
        Some(
            h_flex()
                .relative()
                .size_full()
                .min_w_0()
                .overflow_hidden()
                .child(
                    tabs::strip("doc-tabs", strip)
                        .flex_1()
                        .min_w_0()
                        .lock_scroll_axis()
                        .track_scroll(self.doc_tabs_scroll.handle())
                        .children(tabs)
                        .children(agent_tabs),
                )
                .child(ScrollableMask::vertical_wheel(self.doc_tabs_scroll.handle()))
                .into_any_element(),
        )
    }

    /// The path of the document in tab `ix`.
    fn document_path(&self, ix: usize) -> Option<std::path::PathBuf> {
        self.model.read().docs().get(ix).map(|d| d.path.clone())
    }

    /// Close document `id`'s tab, asking first when it has unsaved changes. Changes
    /// made meanwhile by someone else keep it open.
    pub(super) fn close_doc(&mut self, id: DocumentId, window: &mut Window, cx: &mut Context<Self>) {
        let Some((dirty, title, version)) = self.model.read().document(id).map(|doc| (doc.is_dirty(), doc.title.clone(), doc.changes().version())) else {
            return;
        };
        if !dirty {
            self.send(Command::CloseDocument { id, unsaved: Unsaved::Keep }, window, cx);
            return;
        }
        let answer = prompts::ask_to_save(&format!("Save changes to {title}?"), "Save", window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer.await;
            let _ = this.update_in(cx, |this, window, cx| match choice {
                SaveChoice::Save => this.save_doc_then(id, window, cx, move |this, window, cx| {
                    this.send(Command::CloseDocument { id, unsaved: Unsaved::Keep }, window, cx);
                }),
                SaveChoice::Discard => this.send(Command::CloseDocument { id, unsaved: Unsaved::Discard { version } }, window, cx),
                SaveChoice::Cancel => {}
            });
        })
        .detach();
    }

    /// Save document `id`, then run `then` once it is saved. When something else wrote
    /// its file since it was read, the user chooses: save over it, take the file's
    /// text, or neither.
    pub(super) fn save_doc_then(
        &mut self,
        id: DocumentId,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.send_then(Command::SaveDocument { id, overwrite: false }, window, cx, move |this, reply, window, cx| match reply {
            Reply::Saved(Ok(())) => then(this, window, cx),
            Reply::Saved(Err(SaveError::ChangedOnDisk)) => this.resolve_disk_change(id, window, cx, then),
            _ => {}
        });
    }

    /// Ask what to do about document `id`, whose file something else wrote since it
    /// was read: save over it (then run `then`), or read the file again.
    fn resolve_disk_change(
        &mut self,
        id: DocumentId,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some(title) = self.model.read().document(id).map(|doc| doc.title.clone()) else {
            return;
        };
        let answer = prompts::ask_about_disk_change(&title, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer.await;
            let _ = this.update_in(cx, |this, window, cx| match choice {
                DiskChoice::Overwrite => this.send_then(Command::SaveDocument { id, overwrite: true }, window, cx, move |this, reply, window, cx| {
                    if matches!(reply, Reply::Saved(Ok(()))) {
                        then(this, window, cx);
                    }
                }),
                DiskChoice::Reload => this.send(Command::ReloadDocument { id }, window, cx),
                DiskChoice::Cancel => {}
            });
        })
        .detach();
    }

    /// The editor area with no document open: empty.
    fn render_empty(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(cx.theme().background)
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

/// Give `el` the keys of `find_bar`: Ctrl+F and Ctrl+H open it, Escape closes it.
fn find_bar_actions(el: Div, find_bar: Option<Entity<FindBar>>) -> Div {
    let Some(bar) = find_bar else {
        return el;
    };
    let (open_find, open_replace, close_find) = (bar.clone(), bar.clone(), bar);
    el.on_action(move |_: &Search, window, cx| open_find.update(cx, |bar, cx| bar.open(false, window, cx)))
        .on_action(move |_: &Replace, window, cx| open_replace.update(cx, |bar, cx| bar.open(true, window, cx)))
        .on_action(move |_: &Escape, window, cx| {
            if close_find.read(cx).is_open() {
                close_find.update(cx, |bar, cx| bar.close(window, cx));
            } else {
                cx.propagate();
            }
        })
}
