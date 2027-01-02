//! The menus a mouse opens, roomier than the window around them. The library
//! measures a menu in rems, for larger ones than the desktop's windows have,
//! whose menus would be cramped.

use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{ContextMenu, ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Icon, Selectable, Sizable as _, Size};
use gpui_kit::*;

use crate::with_rem_size;

/// The size of a rem in the menus.
pub const MENU_REM_SIZE: Pixels = px(16.);

/// An entry of a menu: `icon`, with as much space after it as before it, then `label`. In a
/// phone's sheet the icon has the sheet's size and space.
pub fn menu_entry(label: impl Into<SharedString>, icon: impl Into<Icon>) -> PopupMenuItem {
    PopupMenuItem::new(label).icon(icon.into().with_size(Size::Medium).mr_2())
}

/// An element a right click opens a menu on.
pub trait RoomyContextMenu: ContextMenuExt + IntoElement + Sized + 'static {
    /// The element, whose menu `build` fills.
    #[track_caller]
    fn roomy_context_menu(self, build: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static) -> ContextMenu<MenuOwner<Self>> {
        MenuOwner(self).context_menu(build)
    }
}

impl<E: ContextMenuExt + IntoElement + 'static> RoomyContextMenu for E {}

/// A button that opens a menu under it.
pub trait RoomyDropdownMenu {
    /// The button, whose menu `build` fills.
    fn roomy_dropdown_menu(self, build: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static) -> RoomyDropdown;
}

impl RoomyDropdownMenu for Button {
    fn roomy_dropdown_menu(self, build: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static) -> RoomyDropdown {
        RoomyDropdown { button: self, build: Box::new(build) }
    }
}

/// The element of a context menu: the open menu, the only child it is given once it is
/// one, is measured in the menus' rems, and the rest of it in those around it.
pub struct MenuOwner<E>(E);

impl<E: IntoElement> IntoElement for MenuOwner<E> {
    type Element = E::Element;

    fn into_element(self) -> E::Element {
        self.0.into_element()
    }
}

impl<E: ParentElement> ParentElement for MenuOwner<E> {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.0.extend(elements.into_iter().map(|menu| with_rem_size(MENU_REM_SIZE, menu).into_any_element()));
    }
}

impl<E: Styled> Styled for MenuOwner<E> {
    fn style(&mut self) -> &mut StyleRefinement {
        self.0.style()
    }
}

impl<E: InteractiveElement> InteractiveElement for MenuOwner<E> {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.0.interactivity()
    }
}

type BuildMenu = Box<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

/// A button and the menu it opens.
#[derive(IntoElement)]
pub struct RoomyDropdown {
    button: Button,
    build: BuildMenu,
}

impl RenderOnce for RoomyDropdown {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let trigger = Trigger { button: self.button, rem_size: window.rem_size() };
        with_rem_size(MENU_REM_SIZE, trigger.dropdown_menu(self.build))
    }
}

/// The button of a menu, which keeps the rems of what is around it.
struct Trigger {
    button: Button,
    rem_size: Pixels,
}

impl IntoElement for Trigger {
    type Element = crate::WithRemSize;

    fn into_element(self) -> Self::Element {
        with_rem_size(self.rem_size, self.button)
    }
}

impl Styled for Trigger {
    fn style(&mut self) -> &mut StyleRefinement {
        self.button.style()
    }
}

impl InteractiveElement for Trigger {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.button.interactivity()
    }
}

impl Selectable for Trigger {
    fn selected(mut self, selected: bool) -> Self {
        self.button = self.button.selected(selected);
        self
    }

    fn is_selected(&self) -> bool {
        self.button.is_selected()
    }

    fn open(mut self, open: bool) -> Self {
        self.button = self.button.open(open);
        self
    }

    fn is_open(&self) -> bool {
        self.button.is_open()
    }
}

impl DropdownMenu for Trigger {}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::component::button::Button;
    use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{Context, Div, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels, Render, Styled as _, TestAppContext, TestSupportExt as _, Window, canvas, div, px};

    use super::{MENU_REM_SIZE, RoomyContextMenu as _, RoomyDropdownMenu as _};

    /// The size of a rem where it was last drawn, once it was.
    type Seen = Rc<Cell<Option<Pixels>>>;

    /// An element that says in `seen` how large a rem is where it is drawn.
    fn measure(seen: &Seen) -> Div {
        let seen = seen.clone();
        div().size(px(20.)).child(canvas(|_, _, _| {}, move |_, _, window, _| seen.set(Some(window.rem_size()))).size_full())
    }

    /// A row with a context menu above a button with a menu under it.
    #[derive(Default)]
    struct Menus {
        row: Seen,
        row_menu: Seen,
        button: Seen,
        button_menu: Seen,
    }

    impl Render for Menus {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let build = |seen: &Seen| {
                let seen = seen.clone();
                move |menu: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
                    let seen = seen.clone();
                    menu.item(PopupMenuItem::element(move |_, _| measure(&seen)))
                }
            };
            div()
                .size_full()
                .child(div().id("row").test_support().child(measure(&self.row)).roomy_context_menu(build(&self.row_menu)))
                .child(Button::new("button").child(measure(&self.button)).roomy_dropdown_menu(build(&self.button_menu)))
        }
    }

    #[gpui_kit::test]
    fn only_the_open_menu_is_roomier(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let menus = Menus::default();
        let (row, row_menu, button, button_menu) = (menus.row.clone(), menus.row_menu.clone(), menus.button.clone(), menus.button_menu.clone());
        let (_, cx) = cx.add_window_view(|_, _| menus);
        cx.run_until_parked();
        let around = cx.update(|window, _| window.rem_size());
        assert_eq!((row_menu.get(), button_menu.get()), (None, None));

        let at = cx.update(|window, _| window.find("button").bounds().center());
        cx.simulate_click(at, Default::default());
        cx.run_until_parked();
        assert_eq!(button_menu.get(), Some(MENU_REM_SIZE));
        cx.simulate_keystrokes("escape");

        let at = cx.update(|window, _| window.find("row").bounds().center());
        cx.simulate_mouse_down(at, MouseButton::Right, Default::default());
        cx.simulate_mouse_up(at, MouseButton::Right, Default::default());
        cx.run_until_parked();
        assert_eq!(row_menu.get(), Some(MENU_REM_SIZE));

        assert_eq!((row.get(), button.get()), (Some(around), Some(around)));
    }
}
