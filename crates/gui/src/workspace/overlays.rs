//! What floats over a workspace: the palette across the window (Go to File) and
//! the popup a status bar button opens above itself (the status message's details).

use gpui_kit::*;

use super::WorkspaceView;
use crate::ui::palette::{Palette, PaletteDelegate, PaletteEvent};
use crate::ui::popup;
use crate::ui::status_bar::{self, PopupAnchor};

/// The palette shown across the window, with the subscription that closes it.
pub(super) struct OpenPalette {
    view: AnyView,
    _subscription: Subscription,
}

/// The view a status bar button opened above itself.
pub(super) struct StatusPopup {
    /// The button's anchor: it says where the popup goes and which button is lit.
    anchor: PopupAnchor,
    view: AnyView,
    /// Whatever keeps the view's events coming for as long as it is open.
    _subscription: Subscription,
}

impl WorkspaceView {
    /// Show a palette across the window. `on_choice` runs with what the user picked;
    /// closing it without a choice gives the focus back to the document.
    pub(super) fn show_palette<D: PaletteDelegate>(
        &mut self,
        delegate: D,
        on_choice: impl Fn(&mut Self, &D::Choice, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let palette = cx.new(|cx| Palette::new(delegate, window, cx));
        palette.update(cx, |palette, cx| palette.focus(window, cx));
        self.show_palette_view(palette, on_choice, window, cx);
    }

    pub(super) fn show_palette_view<C: 'static, V: Render + EventEmitter<PaletteEvent<C>>>(
        &mut self,
        palette: Entity<V>,
        on_choice: impl Fn(&mut Self, &C, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let subscription = cx.subscribe_in(&palette, window, move |this, _, event: &PaletteEvent<C>, window, cx| {
            this.palette = None;
            match event {
                PaletteEvent::Chosen(choice) => on_choice(this, choice, window, cx),
                PaletteEvent::Dismissed => this.focus_default(window, cx),
            }
            cx.notify();
        });
        self.palette = Some(OpenPalette { view: palette.into(), _subscription: subscription });
        cx.notify();
    }

    /// The palette open now, to tell later whether it still is.
    pub(super) fn open_palette(&self) -> Option<EntityId> {
        self.palette.as_ref().map(|open| open.view.entity_id())
    }

    /// Close the open palette; the focus goes back to the document.
    pub(super) fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        self.focus_default(window, cx);
        cx.notify();
    }

    pub(super) fn palette_view<V: Render>(&self) -> Option<Entity<V>> {
        self.palette.as_ref()?.view.clone().downcast::<V>().ok()
    }

    /// Focus the open palette if it is the one `D` fills, and say whether it was.
    pub(super) fn refocus_palette<D: PaletteDelegate>(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let open = self.palette_view::<Palette<D>>();
        let Some(palette) = open else {
            return false;
        };
        palette.update(cx, |palette, cx| palette.focus(window, cx));
        true
    }

    /// Show `view` above the status bar button at `anchor`, until it is closed.
    pub(super) fn open_status_popup(&mut self, anchor: PopupAnchor, view: AnyView, subscription: Subscription, cx: &mut Context<Self>) {
        self.status_popup = Some(StatusPopup { anchor, view, _subscription: subscription });
        cx.notify();
    }

    /// Close the popup of the button at `anchor`, and say whether it was open.
    pub(super) fn close_status_popup(&mut self, anchor: &PopupAnchor, cx: &mut Context<Self>) -> bool {
        if !self.has_status_popup(anchor) {
            return false;
        }
        self.status_popup = None;
        cx.notify();
        true
    }

    /// Close the open status popup; the focus goes back to the document.
    pub(super) fn dismiss_status_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.status_popup = None;
        self.focus_default(window, cx);
        cx.notify();
    }

    pub(super) fn has_status_popup(&self, anchor: &PopupAnchor) -> bool {
        self.status_popup.as_ref().is_some_and(|popup| popup.anchor.is(anchor))
    }

    pub(super) fn render_status_popup(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let open = self.status_popup.as_ref()?;
        let dismiss = cx.listener(|this, _, window, cx| this.dismiss_status_popup(window, cx));
        Some(status_bar::popup(&open.anchor, open.view.clone(), dismiss))
    }

    pub(super) fn render_palette(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let open = self.palette.as_ref()?;
        let dismiss = cx.listener(|this, _, window, cx| this.close_palette(window, cx));
        // Near the top like VS Code's; a click anywhere else closes it.
        Some(popup::backdrop("palette-backdrop", dismiss).flex().flex_col().items_center().pt(px(44.)).child(open.view.clone()))
    }
}
