//! Shared layout for every phone sheet, including multi-page pickers.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Role, SharedString,
    StatefulInteractiveElement as _, Styled, TestSupportExt as _, Window, div, px,
};
use gpui_kit_material::color::ColorRole;
use gpui_kit_material::components::{Avatar, IconButton, ListItem};
use gpui_kit_material::icons::Icon as MaterialIcon;
use gpui_kit_material::tokens::shape::list_corners;
use gpui_kit_material::tokens::typography::{TEXT_SETTINGS_BODY, TypeRole};

use super::{TOUCH_TARGET, group};

const BADGE: f32 = 52.;
/// The height of the title of a header without a badge.
const TITLE_HEIGHT: f32 = 24.;
const TOP: f32 = 16.;
const BOTTOM: f32 = 7.;
const HEADER_PADDING: f32 = 16.;
const HANDLE_HEIGHT: f32 = 4.;
const HANDLE_GAP: f32 = 12.;
pub(super) const ROW_HEIGHT: Pixels = px(50.);
pub(super) const SECTION_HEIGHT: Pixels = px(26.);
pub(super) const GAP: Pixels = px(10.);
pub(super) const FOOT: Pixels = px(16.);

pub(super) type BackAction = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Draws what a header has at its end.
type DrawEnd = Rc<dyn Fn(&App) -> AnyElement>;

/// A sheet supplies its identity and optional navigation. Layout, typography
/// and the Material badge are owned here, including on nested pages.
#[derive(Clone)]
pub struct SheetHeader {
    title: SharedString,
    /// What its badge shows; without one the title stands alone.
    icon: Option<IconName>,
    subtitle: Option<(Option<IconName>, SharedString)>,
    pub(super) back: Option<(&'static str, BackAction)>,
    /// A button at its end.
    end: Option<DrawEnd>,
}

impl SheetHeader {
    pub fn new(title: impl Into<SharedString>, icon: IconName) -> Self {
        Self { title: title.into(), icon: Some(icon), subtitle: None, back: None, end: None }
    }

    /// Only `title`, without a badge: the name of what a menu is of.
    pub fn named(title: impl Into<SharedString>) -> Self {
        Self { title: title.into(), icon: None, subtitle: None, back: None, end: None }
    }

    pub fn subtitle(mut self, icon: Option<IconName>, text: impl Into<SharedString>) -> Self {
        self.subtitle = Some((icon, text.into()));
        self
    }

    pub fn back(mut self, id: &'static str, action: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.back = Some((id, Rc::new(action)));
        self
    }

    /// Have the button `end` draws, a [`TOUCH_TARGET`] tall, at the end of the title's line.
    pub fn end(mut self, end: impl Fn(&App) -> AnyElement + 'static) -> Self {
        self.end = Some(Rc::new(end));
        self
    }

    /// How tall the header is.
    pub(super) fn height(&self) -> Pixels {
        let content = if self.icon.is_some() || self.back.is_some() {
            px(BADGE)
        } else if self.end.is_some() {
            TOUCH_TARGET
        } else {
            px(TITLE_HEIGHT)
        };
        px(2. * HEADER_PADDING + HANDLE_HEIGHT + HANDLE_GAP + TOP + BOTTOM) + content
    }

    pub(super) fn render(self, cx: &App) -> Div {
        let c = cx.theme().colors;
        let height = self.height();
        let badge = match (self.back, self.icon) {
            (Some((id, action)), _) => Some(
                IconButton::new(id, MaterialIcon::new(IconName::ArrowLeft.path()), "Back")
                    .size(px(BADGE))
                    .rounded_full()
                    .bg(gpui_kit_material::theme::color(ColorRole::PRIMARY_CONTAINER))
                    .text_color(gpui_kit_material::theme::color(ColorRole::ON_PRIMARY_CONTAINER))
                    .on_click(move |event, window, cx| action(event, window, cx))
                    .into_any_element(),
            ),
            (None, Some(icon)) => {
                Some(Avatar::new("sheet-avatar", self.title.clone()).icon(MaterialIcon::new(icon.path())).size(BADGE).into_any_element())
            }
            (None, None) => None,
        };
        let title = v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(3.))
            .child(
                div()
                    .id("sheet-title")
                    .role(Role::Heading)
                    .aria_label(self.title.clone())
                    .test_support()
                    .text_size(px(18.))
                    .when(badge.is_none(), |title| title.line_height(px(TITLE_HEIGHT)))
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(self.title),
            )
            .when_some(self.subtitle, |column, (icon, name)| {
                column.child(
                    h_flex()
                        .id("sheet-subtitle")
                        .test_support()
                        .items_center()
                        .gap(px(5.))
                        .text_color(c.muted_foreground)
                        .map(sheet_detail)
                        .font_weight(FontWeight::NORMAL)
                        .children(icon.map(|icon| Icon::new(icon).with_size(px(14.))))
                        .child(div().flex_1().min_w_0().truncate().child(name)),
                )
            });
        let content = h_flex()
            .w_full()
            .pt(px(TOP))
            .pb(px(BOTTOM))
            .items_center()
            .gap(px(16.))
            .children(badge.map(|badge| div().id("sheet-badge").test_support().flex_none().size(px(BADGE)).child(badge)))
            .child(title)
            .children(self.end.map(|end| end(cx)));
        v_flex()
            .relative()
            .flex_none()
            .h(height)
            .items_center()
            .p(px(HEADER_PADDING))
            .gap(px(HANDLE_GAP))
            .child(
                div().id("sheet-handle").test_support().w(px(32.)).h(px(HANDLE_HEIGHT)).rounded_full().bg(c.muted_foreground.opacity(0.45)),
            )
            .child(content)
    }
}

pub fn sheet_body() -> Div {
    v_flex().flex_none().w_full().gap(GAP).pb(FOOT).text_size(TEXT_SETTINGS_BODY)
}

/// Match Material list supporting text for subtitles, notes and inline values.
pub fn sheet_detail<E: Styled>(element: E) -> E {
    let scale = TypeRole::BodyMedium.scale();
    element.text_size(scale.font_size).line_height(scale.line_height)
}

pub fn sheet_heading(label: impl Into<SharedString>, icon: Option<IconName>, cx: &App) -> Div {
    h_flex()
        .h(SECTION_HEIGHT)
        .pl(px(4.))
        .pt(px(4.))
        .gap(px(8.))
        .items_center()
        .text_size(TEXT_SETTINGS_BODY)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().foreground)
        .children(icon.map(|name| Icon::new(name).with_size(px(16.))))
        .child(label.into())
}

pub fn sheet_group(rows: impl IntoIterator<Item = AnyElement>, cx: &App) -> Div {
    let c = cx.theme().colors;
    group(rows, c.popover, c.foreground.opacity(0.09), px(16.)).rounded(px(12.)).flex_none()
}

/// Use the same inset dividers and outer surface for Material list items.
pub fn sheet_list(rows: impl IntoIterator<Item = ListItem>, cx: &App) -> Div {
    let rows = rows.into_iter().collect::<Vec<_>>();
    let count = rows.len();
    sheet_group(
        rows.into_iter()
            .enumerate()
            // Expressive rows use LabelLarge for trailing values. Explicit corners keep the group stable on press.
            .map(|(index, row)| {
                row.expressive(true).container(ColorRole::SURFACE_CONTAINER).segment(list_corners(index, count)).into_any_element()
            }),
        cx,
    )
}

pub fn sheet_row() -> Div {
    h_flex().w_full().min_h(ROW_HEIGHT).text_size(TEXT_SETTINGS_BODY).items_center().gap(px(14.)).px(px(16.)).py_2()
}

/// How tall a [`sheet_body`] is that has a [`sheet_heading`] and a [`sheet_group`] for each
/// of the sections with `rows` rows, for [`super::bottom_sheet`].
pub fn sheet_sections_height(rows: impl IntoIterator<Item = usize>) -> Pixels {
    rows.into_iter().fold(FOOT, |height, rows| height + SECTION_HEIGHT + GAP + ROW_HEIGHT * rows as f32 + GAP)
}
