//! What floats over a workspace: the palette across the window (Go to File) and
//! the popup a status bar button opens above itself (the branch picker).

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
        let subscription = cx.subscribe_in(&palette, window, move |this, _, event: &PaletteEvent<D::Choice>, window, cx| {
            this.palette = None;
            match event {
                PaletteEvent::Chosen(choice) => on_choice(this, choice, window, cx),
                PaletteEvent::Dismissed => this.focus_default(window, cx),
            }
            cx.notify();
        });
        palette.update(cx, |palette, cx| palette.focus(window, cx));
        self.palette = Some(OpenPalette { view: palette.into(), _subscription: subscription });
        cx.notify();
    }

    /// Show `view` where the palette goes, as the open palette, until it is closed;
    /// `subscription` keeps its events coming meanwhile.
    pub(super) fn show_in_palette_place(&mut self, view: AnyView, subscription: Subscription, cx: &mut Context<Self>) {
        self.palette = Some(OpenPalette { view, _subscription: subscription });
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

    /// Focus the open palette if it is the one `D` fills, and say whether it was.
    pub(super) fn refocus_palette<D: PaletteDelegate>(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let open = self.palette.as_ref().and_then(|open| open.view.clone().downcast::<Palette<D>>().ok());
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

    pub(super) fn has_status_popup(&self, anchor: &PopupAnchor) -> bool {
        self.status_popup.as_ref().is_some_and(|popup| popup.anchor.is(anchor))
    }

    pub(super) fn render_status_popup(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let open = self.status_popup.as_ref()?;
        let dismiss = cx.listener(|this, _, window, cx| {
            this.status_popup = None;
            this.focus_default(window, cx);
            cx.notify();
        });
        Some(status_bar::popup(&open.anchor, open.view.clone(), dismiss))
    }

    pub(super) fn render_palette(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let open = self.palette.as_ref()?;
        let dismiss = cx.listener(|this, _, window, cx| {
            this.palette = None;
            this.focus_default(window, cx);
            cx.notify();
        });
        // Near the top like VS Code's; a click anywhere else closes it.
        Some(popup::backdrop("palette-backdrop", dismiss).flex().flex_col().items_center().pt(px(44.)).child(open.view.clone()))
    }
}
