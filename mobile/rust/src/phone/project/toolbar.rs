//! The bar of a project's pages: below the composer in a thread, floating on the others.

use code_code_touch_kit::with_rem_size;
use gpui_kit::assets::IconName;
use gpui_kit::base::{Tab, Tabs};
use gpui_kit::component::h_flex;
use gpui_kit::{AnyElement, Context, ElementId, IntoElement as _, ParentElement as _, Pixels, StatefulInteractiveElement as _, Styled as _, Window, px, svg};
use gpui_kit_material::components::{Badge, Ripple, TOOLBAR_MARGIN, TOOLBAR_SIZE, Toolbar};
use gpui_kit_material::tokens::typography::BASE_PX;

use super::{Page, ProjectScreen};
use crate::phone::colors::Palette;

/// The most a badge counts; above it, it says "99+".
const MOST_COUNTED: u32 = 99;

impl Page {
    /// Its tab in the bar: its name, its label and its icon.
    fn tab(self) -> (&'static str, &'static str, IconName) {
        match self {
            Page::Explorer => ("explorer", "Explorer", IconName::FolderTree),
            Page::Changes => ("changes", "Changes", IconName::GitCompare),
            Page::Run => ("run", "Run", IconName::Play),
            Page::Data => ("data", "Data", IconName::Database),
            Page::Query => ("query", "Query", IconName::FileCode),
            Page::Results => ("results", "Results", IconName::Table),
            Page::Chat => ("chat", "Chat", IconName::MessageSquare),
        }
    }

    /// The composer may keep focus after Android dismisses the keyboard.
    /// Use the IME inset so the toolbar returns as soon as the keyboard closes.
    fn shows_toolbar(self, thread_open: bool, keyboard_height: Pixels) -> bool {
        let keyboard_closed = keyboard_height <= Pixels::ZERO;
        match self {
            Page::Chat => thread_open && keyboard_closed,
            Page::Query => keyboard_closed,
            _ => true,
        }
    }
}

impl ProjectScreen {
    /// Keep the same icon tabs in chat and on the floating project toolbar.
    pub(super) fn bar(&self, window: &Window, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let insets = window.insets();
        if self.project.is_none() || !self.page.shows_toolbar(self.shown_thread(cx).is_some(), insets.ime.bottom) {
            return None;
        }
        // The floating Material toolbar hugs its contents. Reserve width
        // for its insets so the icons line up across pages.
        const HEIGHT: f32 = 56.;
        const SCALE: f32 = HEIGHT / TOOLBAR_SIZE;
        const PADDING: f32 = 8.;
        const MARGIN_Y: f32 = 8.;
        let safe = insets.effective();
        let available = window.viewport_size().width - safe.left - safe.right;
        let reserved = px(2. * TOOLBAR_MARGIN + 2. * PADDING * SCALE);
        let width = (available - reserved).clamp(px(0.), px(400.));

        let shown = self.pages(cx);
        let pages = shown.iter().enumerate().map(|(index, &destination)| {
            let (name, label, icon) = destination.tab();
            let id = ElementId::NamedChild(ElementId::from("project-pages").into(), name.into());
            let selected = destination == self.page;
            let color = if selected {
                p.foreground
            } else {
                p.muted_foreground
            };
            // Draw the bundled SVGs directly. Material remaps only Play to a much smaller glyph.
            let size = if destination == Page::Run {
                20.
            } else {
                18.
            };
            let icon = svg().path(icon.path()).size(px(size)).flex_shrink_0().text_color(color);
            let icon = if destination == Page::Changes && let Some(badge) = self.git.as_ref().and_then(|git| count_badge(git.changed_files)) {
                badge.anchor(icon).into_any_element()
            } else {
                icon.into_any_element()
            };
            let tab = Tab::new(id.clone())
                .accessibility_label(label)
                .set_position(index + 1, shown.len())
                .selected(selected)
                .flex_1()
                .min_w_0()
                .h(px(47.))
                .rounded_full()
                .styles(|styles| styles.selected(|style| style.bg(p.hover)))
                .cursor_pointer()
                .child(icon)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if destination != Page::Chat || this.page != Page::Chat {
                        this.show(destination, window, cx);
                    }
                }));
            Ripple::new((id, "ripple"), tab).round().ink(p.foreground.into())
        });
        let tabs = Tabs::new("project-pages").aria_label("Project pages").flex().w(width).children(pages);
        let row = h_flex().flex_none().justify_center().h(px(HEIGHT + 2. * MARGIN_Y));
        let rem = px(BASE_PX * SCALE);
        if self.page == Page::Chat {
            return Some(row.w_full().bg(p.elevated).child(with_rem_size(rem, tabs)).into_any_element());
        }
        let bar = Toolbar::new("project-toolbar", "Project tools").item(tabs);
        Some(row.child(with_rem_size(rem, bar)).into_any_element())
    }
}

/// What a badge says of `count` things: nothing for none, at most "99+".
fn count_badge(count: usize) -> Option<Badge> {
    (count > 0).then(|| Badge::large("changes-badge", count.to_string()).max_count(MOST_COUNTED))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_toolbar_leaves_room_for_the_chat_keyboard() {
        assert!(!Page::Chat.shows_toolbar(false, px(0.)));
        assert!(Page::Chat.shows_toolbar(true, px(0.)));
        assert!(!Page::Chat.shows_toolbar(true, px(280.)));
        assert!(Page::Explorer.shows_toolbar(false, px(280.)));
        assert!(Page::Query.shows_toolbar(false, px(0.)));
        assert!(!Page::Query.shows_toolbar(false, px(280.)));
    }

    #[test]
    fn a_badge_counts_the_changes_up_to_99_and_none_shows_nothing() {
        assert_eq!(count_badge(0).and_then(|badge| badge.text()), None);
        assert_eq!(count_badge(5).and_then(|badge| badge.text()), Some("5".into()));
        assert_eq!(count_badge(99).and_then(|badge| badge.text()), Some("99".into()));
        assert_eq!(count_badge(100).and_then(|badge| badge.text()), Some("99+".into()));
    }
}
