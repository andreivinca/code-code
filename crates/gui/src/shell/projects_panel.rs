//! The Projects panel: the list of open projects on the left of the window.

use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::resizable::{HandleEdge, resize_handle};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::Shell;
use code_code_core::plugin::FOLDER_KIND;
use code_code_core::plugin::remote::Connection;
use code_code_core::state::SharedState;
use code_code_core::workspace::RunState;

use crate::theme;
use crate::ui::icons;

/// The list of projects on the left. Shared by every workspace, which places it in its layout.
pub struct ProjectsPanel {
    shell: WeakEntity<Shell>,
    state: SharedState,
    width: Pixels,
}

const MIN_PANEL_WIDTH: Pixels = px(140.);
const MAX_PANEL_WIDTH: Pixels = px(600.);

impl ProjectsPanel {
    /// The panel at the width it had last time.
    pub(super) fn new(shell: WeakEntity<Shell>, state: SharedState) -> Self {
        let width = state.borrow().projects_width.map(px).unwrap_or(px(220.)).clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
        Self { shell, state, width }
    }

    pub fn width(&self) -> Pixels {
        self.width
    }

    /// Whether the panel is shown.
    pub fn is_visible(&self) -> bool {
        !self.state.borrow().projects_hidden
    }

    /// Show the panel, or hide it; saved with the next state write.
    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        let mut state = self.state.borrow_mut();
        state.projects_hidden = !state.projects_hidden;
        cx.notify();
    }
}

/// Dragged while resizing the Projects panel.
struct ResizePanel;

impl Render for ResizePanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

struct Row {
    name: SharedString,
    /// The kind of project: a plugin's, or a folder.
    kind: String,
    detail: SharedString,
    path: PathBuf,
    active: bool,
    run_state: Option<RunState>,
    dirty: bool,
    /// Whether the project runs on another machine.
    remote: bool,
}

impl Render for ProjectsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (fg, muted, hover, active_bg, border) =
            (theme.foreground, theme.muted_foreground, theme.list_hover, theme.list_active, theme.border);
        let background = theme::left_column_bg(theme.sidebar);
        let rows: Vec<Row> = match self.shell.upgrade() {
            Some(shell) => {
                let ide = shell.read(cx).ide().read();
                ide.projects()
                    .iter()
                    .enumerate()
                    .map(|(ix, p)| {
                        let handle = p.handle(ide.frontend());
                        let workspace = handle.as_ref().map(|w| w.read());
                        Row {
                            name: p.name().to_string().into(),
                            kind: p.kind().to_string(),
                            detail: detail(p.detail(), p.remote().map(|remote| (remote.location(), remote.connection()))).into(),
                            path: p.path().to_path_buf(),
                            active: ide.active() == Some(ix),
                            run_state: workspace.as_ref().map(|w| w.run_state()),
                            dirty: workspace.is_some_and(|w| w.dirty_count() > 0),
                            remote: p.is_remote(),
                        }
                    })
                    .collect()
            }
            None => Vec::new(),
        };
        let shell = self.shell.clone();

        let header = h_flex()
            .h(px(30.))
            .flex_none()
            .px_2()
            .gap_1()
            .border_b_1()
            .border_color(border)
            .text_sm()
            .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child("Projects"))
            .child({
                let shell = shell.clone();
                let open_commands = shell.upgrade().map(|s| s.read(cx).open_commands()).unwrap_or_default();
                let remote_commands = shell.upgrade().map(|s| s.read(cx).remote_commands()).unwrap_or_default();
                Button::new("add-project").icon(IconName::Plus).ghost().xsmall().tooltip("Add Project").dropdown_menu(move |mut menu, _, _| {
                    for &label in open_commands.iter() {
                        let shell = shell.clone();
                        menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| prompt_open(shell.clone(), label, false, window, cx)));
                    }
                    let opener = shell.clone();
                    menu = menu.item(PopupMenuItem::new("Open Folder...").on_click(move |_, window, cx| prompt_open(opener.clone(), "Open Folder...", true, window, cx)));
                    if !remote_commands.is_empty() {
                        menu = menu.separator();
                    }
                    for remote in remote_commands.iter() {
                        let (shell, kind) = (shell.clone(), remote.kind);
                        menu = menu.item(PopupMenuItem::new(remote.label).on_click(move |_, window, cx| {
                            let _ = shell.update(cx, |s, cx| s.start_remote_flow(kind, window, cx));
                        }));
                    }
                    menu
                })
            });

        let items = rows.into_iter().enumerate().map(|(ix, row)| {
            let group: SharedString = format!("project-{ix}").into();
            let dot: Option<Hsla> = match row.run_state {
                Some(RunState::Building) => Some(rgb(theme::BUSY).into()),
                Some(RunState::Running) => Some(rgb(theme::RUNNING).into()),
                _ => None,
            };
            let (s_click, s_close, s_menu) = (shell.clone(), shell.clone(), shell.clone());
            let close = div()
                .id(("close-project", ix))
                .size(px(16.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_sm()
                .hover(|s| s.bg(hover))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    let _ = s_close.update(cx, |s, cx| s.close_project_at(ix, window, cx));
                })
                .map(|el| {
                    if row.dirty {
                        el.child(div().size(px(6.)).rounded_full().bg(muted).group_hover(group.clone(), |s| s.invisible()))
                    } else {
                        el.child(div().invisible().group_hover(group.clone(), |s| s.visible()).child(Icon::new(IconName::Close).xsmall().text_color(muted)))
                    }
                });
            let (path, remote) = (row.path.clone(), row.remote);
            let icon = match row.kind.as_str() {
                FOLDER_KIND => Icon::new(IconName::Folder).text_color(rgb(theme::FOLDER)),
                kind => Icon::default().path(icons::project_icon(kind)).text_color(rgb(theme::ACCENT)),
            };
            h_flex()
                .id(("project", ix))
                .group(group.clone())
                .min_h(px(44.))
                .px_2()
                .py_1()
                .gap_2()
                .cursor_pointer()
                .when(row.active, |el| el.bg(active_bg))
                .when(!row.active, |el| el.hover(|s| s.bg(hover)))
                .child(div().size(px(7.)).flex_none().rounded_full().when_some(dot, |d, c| d.bg(c)))
                .child(icon.small())
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            h_flex()
                                .gap_1()
                                .min_w_0()
                                .when(remote, |el| el.child(Icon::default().path(icons::REMOTE).xsmall().flex_none().text_color(rgb(theme::ACCENT))))
                                .child(div().text_sm().truncate().text_color(if row.active { fg } else { muted }).child(row.name.clone())),
                        )
                        .when(!row.detail.is_empty(), |el| {
                            el.child(div().text_xs().truncate().text_color(muted).child(row.detail.clone()))
                        }),
                )
                .child(close)
                .on_click(move |_, window, cx| {
                    let _ = s_click.update(cx, |s, cx| s.activate(ix, window, cx));
                })
                .context_menu(move |menu, _, _| {
                    let (s1, p1, p2) = (s_menu.clone(), path.clone(), path.clone());
                    menu.item(PopupMenuItem::new("Close Project").on_click(move |_, window, cx| {
                        let _ = s1.update(cx, |s, cx| s.close_project_at(ix, window, cx));
                    }))
                    .separator()
                    .item(PopupMenuItem::new("Copy Full Path").on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(p1.display().to_string()));
                    }))
                    .when(!remote, |menu| menu.item(PopupMenuItem::new("Open Containing Folder").on_click(move |_, _, cx| cx.reveal_path(&p2))))
                })
        });

        v_flex()
            .id("projects-panel")
            .relative()
            .w(self.width)
            .h_full()
            .flex_none()
            .bg(background)
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<ResizePanel>, _, cx| {
                this.width = (e.event.position.x - e.bounds.left()).clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
                // Saved with the next state write (switching projects, opening files, closing).
                this.state.borrow_mut().projects_width = Some(f32::from(this.width));
                cx.notify();
            }))
            .child(header)
            .child(v_flex().id("projects-list").flex_1().min_h_0().overflow_y_scroll().children(items))
            .child(
                // The design system's divider, the same one the resizable panels use.
                resize_handle::<ResizePanel, ResizePanel>("projects-resize", Axis::Horizontal)
                    .inside(HandleEdge::Trailing)
                    .on_drag(ResizePanel, |_, _, _, cx| cx.new(|_| ResizePanel)),
            )
    }
}

/// The line under a project's name: the plugin's detail and, for a project of
/// another machine, that machine and whether this engine reaches it.
fn detail(detail: &str, remote: Option<(String, Connection)>) -> String {
    let Some((location, connection)) = remote else {
        return detail.to_string();
    };
    let reach = match connection {
        Connection::Idle | Connection::Online => location,
        Connection::Connecting => format!("{location} (connecting)"),
        Connection::Offline(_) => format!("{location} (offline)"),
    };
    match detail.is_empty() {
        true => reach,
        false => format!("{reach} · {detail}"),
    }
}

/// Ask for a project file, or a folder when `directories`, to open; `label` is the menu entry asking.
fn prompt_open(shell: WeakEntity<Shell>, label: &str, directories: bool, window: &mut Window, cx: &mut App) {
    let prompt = label.trim_end_matches("...").to_string();
    let rx = cx.prompt_for_paths(PathPromptOptions { files: !directories, directories, multiple: false, prompt: Some(prompt.into()) });
    window
        .spawn(cx, async move |cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(path) = paths.into_iter().next() {
                    let _ = cx.update(|window, cx| shell.update(cx, |s, cx| s.open_project(path, window, cx)));
                }
            }
        })
        .detach();
}
