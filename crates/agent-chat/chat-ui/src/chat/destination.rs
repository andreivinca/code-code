//! Where the thread shown works, beside its title in the header: for a thread made with
//! its project's commit pinned, a button opening the menu of where it works and on which
//! branch (`crate::work_in`); read-only for any other thread, and once a worktree is
//! removed: its folder on the project's branch or the branch of its worktree.

use std::path::Path;

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    Anchor, AnyElement, AppContext as _, Context, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use loft_protocol::{CheckoutOrigin, Thread, ThreadId, ThreadWorkspace};

use super::ChatView;
use crate::theme::Palette;
use crate::work_in::{WorkInEvent, WorkInPicker};

/// The name of the worktree folder at `path`.
fn folder(path: &str) -> String {
    Path::new(path).file_name().map_or_else(
        || path.to_owned(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// Where a thread works or will work, for people.
fn destination(thread: &Thread) -> String {
    let worktree = thread
        .checkout_origin
        .as_ref()
        .map_or("its own", |origin| origin.worktree_name.as_str());
    match &thread.workspace {
        ThreadWorkspace::Local => "Works in the project's files".to_owned(),
        ThreadWorkspace::NewWorktree { .. } => format!("Will work in worktree {worktree}"),
        ThreadWorkspace::Worktree { path, branch, .. } => {
            format!("Works in worktree {}, on {branch}", folder(path))
        }
        ThreadWorkspace::Released { path, branch, .. } => {
            format!(
                "Worked in worktree {}, on {branch}, since removed",
                folder(path)
            )
        }
    }
}

/// Whether `thread`, made with its project's commit pinned, has the menu of where it
/// works: unless its worktree was removed.
fn has_menu(thread: &Thread) -> bool {
    thread.checkout_origin.is_some()
        && matches!(
            thread.workspace,
            ThreadWorkspace::Local
                | ThreadWorkspace::NewWorktree { .. }
                | ThreadWorkspace::Worktree { .. }
        )
}

impl ChatView {
    /// Where the thread shown works, for the header beside its title; `None` when it is
    /// not known.
    pub(super) fn render_destination(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let store = self.store.read(cx);
        let thread = store.selected.as_ref().and_then(|id| {
            store
                .workspace
                .threads
                .iter()
                .find(|thread| &thread.id == id)
        })?;
        let thread = thread.clone();
        let local_label = store.git().and_then(|git| git.branch.as_ref()).map(|branch| {
            if p.phone { branch.clone() } else { format!("Local · {branch}") }
        });
        match thread.checkout_origin.as_ref() {
            Some(origin) => Some(self.render_pinned_place(&thread, origin, local_label, p, cx)),
            None => {
                unpinned_place(&thread, local_label).map(|(label, says)| fixed_place(label, says, p.phone, p))
            }
        }
    }

    /// Where `thread`, whose worktree starts at `origin`, works: in a worktree, or in the
    /// project's checkout, described by `local_label` when the branch is known. A
    /// button opening the menu of where it works and on which branch, read-only once its
    /// worktree was removed.
    fn render_pinned_place(
        &self,
        thread: &Thread,
        origin: &CheckoutOrigin,
        local_label: Option<String>,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let branch_icon = p.phone && matches!(thread.workspace, ThreadWorkspace::Local);
        let label = match &thread.workspace {
            ThreadWorkspace::Local if branch_icon => local_label.unwrap_or_default(),
            ThreadWorkspace::Local => local_label.unwrap_or_else(|| "Local".to_owned()),
            ThreadWorkspace::NewWorktree { .. } => {
                format!("New worktree · {}", origin.worktree_name)
            }
            ThreadWorkspace::Worktree { path, .. } => format!("Worktree · {}", folder(path)),
            ThreadWorkspace::Released { path, .. } => folder(path),
        };
        if !has_menu(thread) {
            return fixed_place(label, destination(thread), false, p);
        }
        let picker = self.work_in.as_ref().map(|(picker, _)| picker.clone());
        let focus = picker.as_ref().map(|picker| picker.focus_handle(cx));
        let trigger = Button::new("thread-destination")
            .custom(p.ghost)
            .small()
            .when(branch_icon, |button| button.icon(IconName::GitBranch))
            .map(|button| if label.is_empty() {
                button.accessibility_label("Work in")
            } else {
                button.label(label)
            })
            .dropdown_caret(true)
            .tooltip("Where the thread works and the branch it works on");
        let id = thread.id.clone();
        if p.phone {
            return trigger.on_click(cx.listener(move |this, _, window, cx| {
                this.show_work_in(id.clone(), true, window, cx);
            })).into_any_element();
        }
        Popover::new("thread-destination-menu")
            .anchor(Anchor::TopRight)
            .appearance(false)
            .open(picker.is_some())
            .when_some(focus, |popover, focus| popover.track_focus(&focus))
            .on_open_change(cx.listener(move |this, open: &bool, window, cx| {
                this.show_work_in(id.clone(), *open, window, cx);
            }))
            .trigger(trigger)
            .content(move |_, _, _| div().children(picker.clone()))
            .into_any_element()
    }

    /// Open the menu of where the thread `id` works, or close it.
    fn show_work_in(
        &mut self,
        id: ThreadId,
        open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.work_in = open.then(|| {
            let store = self.store.clone();
            let picker = cx.new(|cx| WorkInPicker::new(store, id, window, cx));
            let phone = Palette::of(cx).phone;
            if phone {
                let view = cx.entity().downgrade();
                let content = picker.clone();
                code_code_touch_kit::bottom_sheet(window, cx, move |cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.work_in = None;
                        cx.notify();
                    });
                }, move |_, cx| {
                    let (title, height) = content.update(cx, |picker, cx| picker.sheet_header(cx));
                    (title, height, content.clone())
                });
            }
            let closed = cx.subscribe_in(&picker, window, move |this, _, event, window, cx| match event {
                WorkInEvent::Close => {
                    if phone {
                        code_code_touch_kit::close_bottom_sheet(window, cx);
                    }
                    this.work_in = None;
                    cx.notify();
                }
            });
            (picker, closed)
        });
        cx.notify();
    }
}

/// Where `thread`, made without its project's commit pinned, works, as a label and the
/// words of its tooltip: the folder it works in, on the project's `branch`, or the
/// branch of its worktree; `None` when that is not known.
fn unpinned_place(thread: &Thread, local_label: Option<String>) -> Option<(String, String)> {
    match &thread.workspace {
        ThreadWorkspace::Local => local_label.map(|label| (label, format!("Works in {}", thread.cwd))),
        ThreadWorkspace::Worktree { branch, .. } | ThreadWorkspace::Released { branch, .. } => {
            Some((branch.clone(), destination(thread)))
        }
        ThreadWorkspace::NewWorktree { .. } => None,
    }
}

/// Where a thread works, `label`, read-only, `says` in its tooltip.
fn fixed_place(label: String, says: String, branch_icon: bool, p: &Palette) -> AnyElement {
    div()
        .id("thread-destination")
        .flex_none()
        .px_2()
        .py_0p5()
        .rounded(px(6.))
        .border_1()
        .border_color(p.border)
        .text_xs()
        .text_color(p.muted_foreground)
        .when(branch_icon, |d| d.flex().items_center().gap_1().child(Icon::new(IconName::GitBranch).small()))
        .child(label)
        .tooltip(move |window, cx| Tooltip::new(says.clone()).build(window, cx))
        .into_any_element()
}
