//! The phone's headers and back buttons.

use code_code_touch_kit::{TOUCH_TARGET, with_rem_size};
use gpui_kit::assets::IconName;
use gpui_kit::component::{StyledExt as _, h_flex};
use gpui_kit::{AnyElement, App, ClickEvent, Context, Div, ElementId, EventEmitter, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px};
use gpui_kit_material::components::{Badge, ButtonSize, ButtonVariant, IconButton, MaterialButton, MaterialTooltip, TOP_APP_BAR_HEIGHT, TopAppBar, TopAppBarVariant};
use gpui_kit_material::icons::Icon as MaterialIcon;
use gpui_kit_material::tokens::typography::BASE_PX;

use super::{LG, MD, SM};
use crate::phone::Ask;
use crate::phone::colors::Palette;

/// The most a badge counts; above it, it says "99+".
const MOST_COUNTED: u32 = 99;

/// The size of a header's title (Sabra2's `titleLarge`).
const TITLE_SIZE: Pixels = px(18.);

/// Override Material's animated press radius and hover fill. The built-in
/// ripple uses the same final corners as the button surface.
pub(in crate::phone) fn round_button(id: impl Into<ElementId>, icon: impl Into<MaterialIcon>, label: &'static str, surface: Hsla) -> IconButton {
    IconButton::new(id, icon, label).flex_none().rounded_full().bg(surface)
}

/// A small Material app bar with the same title and action insets as the
/// phone's headers, its `actions` as far apart as theirs. The library supplies
/// 16dp before the title and 4dp after the actions at the default scale.
pub(in crate::phone) fn app_bar(id: &'static str, title: &'static str, actions: impl IntoIterator<Item = AnyElement>) -> impl IntoElement {
    let scale = f32::from(TOUCH_TARGET + SM * 2.) / TOP_APP_BAR_HEIGHT;
    let title = div()
        .id((ElementId::from(id), "title"))
        .role(Role::Heading)
        .aria_label(title)
        .pl(MD + LG - px(16. * scale))
        .truncate()
        .font_semibold()
        .text_size(TITLE_SIZE)
        .child(title);
    let bar = TopAppBar::new(id, TopAppBarVariant::Small).title_content(title).action(h_flex().gap(SM).mr(MD - px(4. * scale)).children(actions));
    with_rem_size(px(BASE_PX * scale), bar)
}

/// The round actions in the header and machine bands share their touch size
/// and surface. Material supplies the tooltip, focus ring and press feedback.
pub(in crate::phone) fn icon_action(
    id: impl Into<ElementId>,
    icon: impl Into<MaterialIcon>,
    label: &'static str,
    p: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> MaterialTooltip {
    let id = id.into();
    let button = round_button(id.clone(), icon, label, p.elevated).button_size(ButtonSize::ExtraSmall).size(TOUCH_TARGET).on_click(on_click);
    MaterialTooltip::plain((id, "tip"), label).trigger(button)
}

/// An [`icon_action`] showing `drawing` in place of an icon of one color.
pub(in crate::phone) fn drawn_action(
    id: impl Into<ElementId>,
    drawing: AnyElement,
    label: impl Into<SharedString>,
    p: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> MaterialTooltip {
    let (id, label) = (id.into(), label.into());
    let button = MaterialButton::new(id.clone())
        .variant(ButtonVariant::Text)
        .accessibility_label(label.clone())
        .flex_none()
        .size(TOUCH_TARGET)
        .min_w(TOUCH_TARGET)
        .p_0()
        .rounded_full()
        .bg(p.elevated)
        .child(drawing)
        .on_click(on_click);
    MaterialTooltip::plain((id, "tip"), label).trigger(button)
}

/// The badge `id` saying how many things there are: nothing for none, at most "99+".
pub(in crate::phone) fn count_badge(id: &'static str, count: usize) -> Option<Badge> {
    (count > 0).then(|| Badge::large(id, count.to_string()).max_count(MOST_COUNTED))
}

/// The top row, as Sabra2's: the way back (`back`) and what the screen does
/// (`end`) as round buttons, the screen's `title` between them.
pub(in crate::phone) fn header(back: Option<IconButton>, title: impl Into<SharedString>, end: impl IntoIterator<Item = AnyElement>, p: &Palette) -> Div {
    header_row(back, div().flex_1().min_w_0().px(LG).truncate().text_size(TITLE_SIZE).font_semibold().text_color(p.foreground).child(title.into()), end)
}

/// The top row with `middle` in place of the screen's title.
pub(in crate::phone) fn header_row(back: Option<IconButton>, middle: Div, end: impl IntoIterator<Item = AnyElement>) -> Div {
    h_flex()
        .flex_none()
        .px(MD)
        .py(SM)
        .gap(SM)
        .items_center()
        .children(back)
        .child(middle)
        .children(end)
}

/// The button back to the screen below.
pub(in crate::phone) fn back<T: EventEmitter<Ask>>(cx: &mut Context<T>) -> IconButton {
    let p = Palette::of(cx);
    header_button("back", IconName::ArrowLeft, "Back", &p).on_click(cx.listener(|_, _, _, cx| cx.emit(Ask::Back)))
}

/// A header action with a 20dp icon in the phone's round touch target.
pub(in crate::phone) fn header_button(id: impl Into<ElementId>, icon: IconName, label: &'static str, p: &Palette) -> IconButton {
    top_button(id, MaterialIcon::new(icon.path()), label, p)
}

/// A header action whose icon has a `color` that says something.
pub(in crate::phone) fn colored_button(id: impl Into<ElementId>, icon: IconName, color: Hsla, label: &'static str, p: &Palette) -> IconButton {
    top_button(id, MaterialIcon::new(icon.path()).color(color), label, p)
}

/// What the header's actions share: the round target of `icon`.
fn top_button(id: impl Into<ElementId>, icon: MaterialIcon, label: &'static str, p: &Palette) -> IconButton {
    round_button(id, icon, label, p.elevated).button_size(ButtonSize::ExtraSmall).size(TOUCH_TARGET)
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Render, TestAppContext, rgb};
    use gpui_kit_material::components::InteractionPreview;
    use gpui_material_symbols::Symbol;

    use super::*;

    struct Buttons;

    impl Render for Buttons {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            use InteractionPreview::{Enabled, Hovered, Pressed};
            h_flex().children([Enabled, Hovered, Pressed].map(|state| {
                round_button(state.name(), Symbol::ADD, "Add", rgb(0x292b31).into()).size(TOUCH_TARGET).preview_state(state)
            }))
        }
    }

    #[test]
    fn a_badge_counts_the_changes_up_to_99_and_none_shows_nothing() {
        assert_eq!(count_badge("badge", 0).and_then(|badge| badge.text()), None);
        assert_eq!(count_badge("badge", 5).and_then(|badge| badge.text()), Some("5".into()));
        assert_eq!(count_badge("badge", 99).and_then(|badge| badge.text()), Some("99".into()));
        assert_eq!(count_badge("badge", 100).and_then(|badge| badge.text()), Some("99+".into()));
    }

    #[gpui_kit::test]
    fn round_buttons_keep_their_shape_and_fill_on_hover_and_press(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|_, _| Buttons);
        cx.run_until_parked();
        cx.update(|window, _| {
            let diameter = f32::from(TOUCH_TARGET) * window.scale_factor();
            // GPUI paints a rectangular interior and four rounded edge strips.
            // Only the top strip spans the whole width at the top edge.
            let surfaces: Vec<_> = window.painted_quads().into_iter()
                .filter(|q| q.bounds.size.width.0 == diameter && q.bounds.size.height.0 == diameter)
                .filter(|q| q.content_mask.bounds.top() <= q.bounds.top() && q.content_mask.bounds.size.width.0 >= diameter)
                .collect();
            assert_eq!(surfaces.len(), 3);
            for surface in &surfaces {
                assert_eq!(surface.background, surfaces[0].background);
                let r = surface.corner_radii;
                assert!([r.top_left, r.top_right, r.bottom_left, r.bottom_right].iter().all(|radius| radius.0 >= diameter / 2.));
            }
        });
    }
}
