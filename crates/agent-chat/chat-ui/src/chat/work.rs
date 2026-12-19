//! What a thread's work leaves besides its conversation: the artifacts it published
//! and its subagents, which the Artifacts button at the end of its header lists, the
//! subagents as a category of its menu, and where the program showing the chat has no
//! other place for them, the pages of the project the thread works in. A subagent
//! opens in the program showing the chat, an artifact in the browser. When something
//! comes the user has not seen (after they last opened its menu, or after the thread
//! first showed), the button flashes twice as it fills while hovered, then a dot
//! pulses on it until they open its menu, where what is new is marked until it closes.

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Icon, Sizable as _, h_flex};
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, Context, ElementId, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, TestSupportExt as _, div,
    prelude::FluentBuilder as _, px,
};
use code_code_touch_kit::{SheetHeader, sheet_detail, with_rem_size};
use gpui_kit_material::components::{Badge, BadgeColor, IconButton};
use gpui_kit_material::icons::Icon as MaterialIcon;
use gpui_kit_material::tokens::typography::BASE_PX;
use loft_client::model::ThreadModel;
use loft_protocol::{ItemBody, ItemId, ThreadId, ToolKind};

use super::ChatView;
use crate::artifacts::Published;
use crate::items::subagent_status;
use crate::spinner::Spinner;
use crate::store::{AppStore, ProjectPage};
use crate::theme::Palette;

/// How long the button flashes for what is new, and how many times.
const FLASH: Duration = Duration::from_millis(1200);
const FLASHES: f32 = 2.;

/// What of a thread's work the user has seen: its subagents, and its artifacts each at
/// one version.
pub(super) type Seen = HashSet<String>;

/// A subagent of a thread, as its menu lists it.
#[derive(Clone)]
struct Subagent {
    item: ItemId,
    title: String,
    running: bool,
    /// How long it ran, or has run so far.
    elapsed: Option<String>,
}

impl ChatView {
    /// Take what the thread shown has done so far as seen, the first time it shows.
    pub(super) fn see_work_first_shown(&mut self, cx: &mut Context<Self>) {
        let Some(thread) = self.store.read(cx).selected_thread() else {
            return;
        };
        let Some(model) = thread.read(cx).model.as_ref() else {
            return;
        };
        if !self.work_seen.contains_key(&model.thread.id) {
            let seen = work_of(&subagents(model), &crate::artifacts::of_thread(model));
            self.work_seen.insert(model.thread.id.clone(), seen);
        }
    }

    /// The thread's Artifacts menu. On phones the project toolbar owns Changes.
    pub(super) fn render_work_menu(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let store = self.store.read(cx);
        let actions = store.host_actions();
        let thread = store.selected_thread()?;
        let state = thread.read(cx);
        let model = state.model.as_ref()?;
        let subagents = if actions.open_agent { subagents(model) } else { Vec::new() };
        let artifacts = if actions.open_artifact { crate::artifacts::of_thread(model) } else { Vec::new() };
        let branch = store.git().and_then(|git| git.branch.clone());
        let changed = store.git().map(|git| git.changed_files).filter(|count| *count > 0);
        if subagents.is_empty() && artifacts.is_empty() && changed.is_none() && branch.is_none() && !actions.pages {
            return None;
        }
        let listed = artifacts.len() + subagents.len() + usize::from(!(p.phone && actions.pages) && changed.is_some());
        let running = subagents.iter().any(|subagent| subagent.running);
        let work = work_of(&subagents, &artifacts);
        let seen = self.work_seen.get(&model.thread.id).cloned().unwrap_or_default();
        let unseen = !work.is_subset(&seen);
        let (store, thread_id, palette) = (self.store.clone(), model.thread.id.clone(), p.clone());
        let (view, seen_thread) = (cx.entity().downgrade(), thread_id.clone());
        let flash = flash_id(&work);
        let header_branch = branch.clone();
        let choices = move || {
            let git = Git { branch: branch.clone(), changed };
            let shown = Shown { git: &git, pages: actions.pages, subagents: &subagents, artifacts: &artifacts, seen: &seen };
            work_menu(&store, &thread_id, &shown, &palette)
        };
        let changed = move |open: bool, cx: &mut gpui_kit::App| {
            let shown = open.then(|| (seen_thread.clone(), work.clone()));
            let _ = view.update(cx, |view, cx| {
                // Seen once the menu closes: open, it marks what is new.
                if let Some((thread_id, work)) = std::mem::replace(&mut view.work_shown, shown) {
                    view.work_seen.entry(thread_id).or_default().extend(work);
                }
                cx.notify();
            });
        };
        let button = if p.phone {
            let button = IconButton::new("thread-work", MaterialIcon::new(IconName::LayoutDashboard.path()), "Artifacts")
                .size(p.touch).rounded_full().bg(p.accent_soft);
            button.on_click(move |_, window, cx| {
                let changed = changed.clone();
                changed(true, cx);
                let mut header = SheetHeader::new("Artifacts", IconName::LayoutDashboard);
                if let Some(branch) = &header_branch {
                    header = header.subtitle(Some(IconName::GitBranch), branch.clone());
                }
                code_code_touch_kit::open_grouped_menu(
                    header,
                    |section| match section {
                        "Published" => Some(IconName::LayoutDashboard),
                        "Subagents" => Some(IconName::Bot),
                        _ => None,
                    },
                    choices(), move |cx| changed(false, cx), window, cx,
                );
            }).into_any_element()
        } else {
            let summary = h_flex()
                .gap_1()
                .items_center()
                .text_xs()
                .children(running.then(|| Spinner::new().xsmall().color(p.accent)))
                .child(Icon::new(IconName::LayoutDashboard).xsmall())
                .child(listed.to_string());
            let button = Button::new("thread-work")
                .custom(p.ghost)
                .small()
                .rounded(px(8.))
                .child(summary)
                .dropdown_caret(true)
                .tooltip("Artifacts");
            button.dropdown_menu_with_anchor(gpui_kit::Anchor::TopRight, move |menu, _, _| {
                choices().into_iter().fold(menu.min_w(px(280.)).max_w(px(420.)), |menu, item| menu.item(item))
            })
            .on_open_change(move |open, _, cx| changed(*open, cx)).into_any_element()
        };
        // The flash and the dot are the button's siblings, never around it: the
        // menu keeps its state by the button's place, which must not change as
        // they come and go, or the click that opens it would close it again.
        let mut shown = div().relative().flex_none().child(button);
        if unseen {
            let dot = div().absolute().right(px(2.))
                .map(|dot| if p.phone { dot.bottom(px(3.)) } else { dot.top(px(2.)) })
                .child(crate::items::pulsing_dot(7., p));
            if cx.reduce_motion() {
                shown = shown.child(dot);
            } else {
                let fill = p.accent;
                let flash_surface = div().absolute().inset_0().map(|layer| {
                    if p.phone { layer.rounded_full() } else { layer.rounded(px(8.)) }
                });
                let flashing = flash_surface.with_animation(
                    ElementId::NamedChild(flash.clone().into(), "fill".into()),
                    Animation::new(FLASH),
                    move |layer, at| layer.bg(fill.opacity(crate::theme::GHOST_HOVER_OPACITY * flashed(at))),
                );
                let dot = dot.with_animation(ElementId::NamedChild(flash.into(), "dot".into()), Animation::new(FLASH), |dot, at| {
                    dot.opacity(if at < 1. { 0. } else { 1. })
                });
                shown = shown.child(flashing).child(dot);
            }
        }
        if !p.phone {
            return Some(shown.into_any_element());
        }
        if running {
            shown = shown.child(div().absolute().bottom_0().left_0().child(Spinner::new().xsmall().color(p.accent)));
        }
        if listed > 0 {
            let count = Badge::large("artifacts-count", listed.to_string()).max_count(99).color(BadgeColor::Primary);
            shown = shown.child(div().absolute().top(-px(3.)).right_0().child(count));
        }
        Some(with_rem_size(px(BASE_PX), shown).into_any_element())
    }
}

/// The subagents of `model`'s thread, in the order it started them.
fn subagents(model: &ThreadModel) -> Vec<Subagent> {
    crate::artifacts::work_items(model)
        .into_iter()
        .filter(|item| item.parent_id.is_none())
        .filter_map(|item| {
            let ItemBody::ToolCall { tool_kind: ToolKind::Subagent, title, .. } = &item.body else {
                return None;
            };
            let status = subagent_status(model, item);
            Some(Subagent { item: item.id.clone(), title: title.clone(), running: status.running, elapsed: status.elapsed })
        })
        .collect()
}

/// What `subagents` and `artifacts` are, for telling what the user has not seen: each
/// subagent, and each artifact at its version.
fn work_of(subagents: &[Subagent], artifacts: &[Published]) -> Seen {
    let subagents = subagents.iter().map(subagent_key);
    let artifacts = artifacts.iter().map(artifact_key);
    subagents.chain(artifacts).collect()
}

/// How the user's [`Seen`] names `subagent`.
fn subagent_key(subagent: &Subagent) -> String {
    format!("subagent {}", subagent.item)
}

/// How the user's [`Seen`] names `artifact`, at its version: a new version is new.
fn artifact_key(artifact: &Published) -> String {
    format!("artifact {} {:?}", artifact.key(), artifact.version)
}

/// The id of the button's flash for `work`: a new one whenever something comes, so the
/// flash plays once for it.
fn flash_id(work: &Seen) -> ElementId {
    let mut keys: Vec<&String> = work.iter().collect();
    keys.sort();
    let mut hasher = DefaultHasher::new();
    keys.hash(&mut hasher);
    ElementId::Name(format!("thread-work-flash-{:x}", hasher.finish()).into())
}

/// How much the button fills at point `at` (0 to 1) of its flash: up and down
/// [`FLASHES`] times, empty at the end.
fn flashed(at: f32) -> f32 {
    let phase = (at * FLASHES).fract();
    1. - (2. * phase - 1.).abs()
}

/// The project's pages the menu lists where the program showing the chat shows them
/// from it: each with its row's id, title and icon.
const PAGES: [(ProjectPage, &str, &str, IconName); 3] = [
    (ProjectPage::Explorer, "work-explorer", "Explorer", IconName::FolderTree),
    (ProjectPage::Search, "work-search", "Search", IconName::Search),
    (ProjectPage::Run, "work-run", "Run", IconName::Play),
];

/// What the menu shows of the project's repository.
struct Git {
    /// The branch checked out.
    branch: Option<String>,
    /// How many files are changed, when any are.
    changed: Option<usize>,
}

/// What the menu lists.
struct Shown<'a> {
    git: &'a Git,
    /// Whether the host offers project pages, including Changes with no files.
    pages: bool,
    subagents: &'a [Subagent],
    artifacts: &'a [Published],
    /// What of the thread's work the user has seen; the rest is marked new.
    seen: &'a Seen,
}

/// Project actions for hosts without a toolbar, followed by published artifacts and subagents.
fn work_menu(store: &Entity<AppStore>, thread_id: &ThreadId, shown: &Shown, p: &Palette) -> Vec<PopupMenuItem> {
    let Shown { git, pages, subagents, artifacts, seen } = *shown;
    let mut menu = Vec::new();
    if !p.phone && let Some(branch) = git.branch.clone() {
        let p = p.clone();
        menu.push(PopupMenuItem::element(move |_, _| {
            let mark = Icon::new(IconName::GitBranch).xsmall().text_color(p.muted_foreground).into_any_element();
            let shown = row(mark, branch.clone(), false, None, &p);
            div().id("work-branch").w_full().child(shown).test_support().into_any_element()
        }));
    }
    let toolbar = p.phone && pages;
    if !toolbar && (git.changed.is_some() || pages) {
        let (store, thread_id, p, count) = (store.clone(), thread_id.clone(), p.clone(), git.changed);
        menu.push(
            PopupMenuItem::element(move |_, _| {
                let mark = menu_icon(IconName::GitCompare, &p).text_color(p.muted_foreground).into_any_element();
                let shown = row(mark, "Changed files".to_string(), false, count.map(|count| count.to_string()), &p);
                div().id("work-changed-files").w_full().child(shown).test_support().into_any_element()
            })
            .on_click(move |_, _, cx| {
                let thread_id = thread_id.clone();
                store.update(cx, |store, cx| store.show_changes(thread_id, cx));
            }),
        );
    }
    if pages && !p.phone {
        for (page, name, title, icon) in PAGES {
            let (store, thread_id, p) = (store.clone(), thread_id.clone(), p.clone());
            menu.push(
                PopupMenuItem::element(move |_, _| {
                    let mark = menu_icon(icon, &p).text_color(p.muted_foreground).into_any_element();
                    div().id(name).w_full().child(row(mark, title.to_string(), false, None, &p)).test_support().into_any_element()
                })
                .on_click(move |_, _, cx| {
                    let thread_id = thread_id.clone();
                    store.update(cx, |store, cx| store.show_page(thread_id, page, cx));
                }),
            );
        }
    }
    if !menu.is_empty() && (!artifacts.is_empty() || !subagents.is_empty()) {
        menu.push(PopupMenuItem::separator());
    }
    if !artifacts.is_empty() {
        menu.push(PopupMenuItem::label(if p.phone { "Published" } else { "Artifacts" }));
    }
    for artifact in artifacts {
        let (store, thread_id, title) = (store.clone(), thread_id.clone(), artifact.title.clone());
        let (shown, p) = (artifact.clone(), p.clone());
        let new = !seen.contains(&artifact_key(artifact));
        menu.push(
            PopupMenuItem::element(move |_, _| {
                let mark = menu_icon(IconName::LayoutDashboard, &p).text_color(p.accent).into_any_element();
                let version = if p.phone {
                    shown.version.map(|version| format!("v{version}"))
                } else {
                    Some(shown.version.map(|version| format!("v{version} ↗")).unwrap_or_else(|| "↗".to_string()))
                };
                row(mark, shown.title.clone(), new, version, &p)
            })
            .accessibility_label(title.clone())
            .on_click(move |_, _, cx| {
                let (thread_id, title) = (thread_id.clone(), title.clone());
                store.update(cx, |store, cx| store.open_artifact(thread_id, title, cx));
            }),
        );
    }
    if !subagents.is_empty() && !artifacts.is_empty() {
        menu.push(PopupMenuItem::separator());
    }
    if !subagents.is_empty() {
        menu.push(PopupMenuItem::label("Subagents"));
    }
    for subagent in subagents {
        let (store, thread_id, item) = (store.clone(), thread_id.clone(), subagent.item.clone());
        let (shown, p) = (subagent.clone(), p.clone());
        let new = !seen.contains(&subagent_key(subagent));
        menu.push(
            PopupMenuItem::element(move |_, _| {
                let mark = match shown.running {
                    true => Spinner::new().xsmall().color(p.accent).into_any_element(),
                    false => menu_icon(IconName::Bot, &p).text_color(p.muted_foreground).into_any_element(),
                };
                row(mark, shown.title.clone(), new, shown.elapsed.clone(), &p)
            })
            .on_click(move |_, _, cx| {
                let (thread_id, item) = (thread_id.clone(), item.clone());
                store.update(cx, |store, cx| store.open_agent(thread_id, item, cx));
            }),
        );
    }
    if p.phone && menu.is_empty() {
        let muted = p.muted_foreground;
        menu.push(PopupMenuItem::element(move |_, _| {
            div().id("work-empty").w_full().text_color(muted).child("No artifacts or subagents yet.").test_support().into_any_element()
        }));
    }
    menu
}

fn menu_icon(name: IconName, p: &Palette) -> Icon {
    let icon = Icon::new(name);
    if p.phone { icon.with_size(px(20.)) } else { icon.xsmall() }
}

/// A row of the menu: `mark`, `title` (marked when `new`), and `detail` at its end.
fn row(mark: AnyElement, title: String, new: bool, detail: Option<String>, p: &Palette) -> AnyElement {
    let new_mark = div()
        .flex_none()
        .px_1p5()
        .rounded(px(5.))
        .bg(p.accent_soft)
        .text_xs()
        .when(p.phone, sheet_detail)
        .text_color(p.accent)
        .font_weight(FontWeight::MEDIUM)
        .child("New");
    h_flex()
        .w_full()
        .gap_2()
        .when(p.phone, |row| row.gap(px(14.)))
        .items_center()
        .child(div().flex_none().child(mark))
        .child(div().flex_1().min_w_0().truncate().when(new, |title| title.font_weight(FontWeight::SEMIBOLD)).child(title))
        .when(new, |row| row.child(new_mark))
        .children(detail.map(|detail| div().flex_none().text_xs().when(p.phone, sheet_detail).text_color(p.muted_foreground).child(detail)))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::flashed;

    #[test]
    fn the_button_fills_twice_and_ends_empty() {
        let fills: Vec<f32> = [0., 0.25, 0.5, 0.75, 1.].into_iter().map(flashed).collect();
        assert_eq!(fills, [0., 1., 0., 1., 0.]);
    }
}
