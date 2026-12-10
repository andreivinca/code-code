//! A palette: a query box over a list of rows, floating over the window. Go to
//! File and the branch picker are palettes; so will the commands be.
//!
//! The palette draws the box and handles the keys. What it lists, and what choosing
//! a row means, comes from its [`PaletteDelegate`].

use gpui_kit::component::Sizable as _;
use gpui_kit::component::command::{Command, CommandItem, CommandState};
use gpui_kit::*;

use super::popup;

/// One row of a palette, and what choosing it yields.
pub struct PaletteRow<C> {
    pub item: CommandItem,
    pub choice: C,
}

/// The contents of a [`Palette`].
pub trait PaletteDelegate: Sized + 'static {
    /// What choosing a row yields.
    type Choice: Clone + 'static;

    /// The element id of the palette.
    const ID: &'static str;
    const WIDTH: Pixels;
    /// The list scrolls past this height.
    const MAX_HEIGHT: Pixels;
    /// A larger query box and rows.
    const LARGE: bool = false;
    /// Narrower than [`Self::WIDTH`] in a window too small for it (for palettes
    /// shown across the window).
    const SHRINKS_WITH_WINDOW: bool = false;
    /// Whether [`Self::rows`] matches the query itself. Otherwise the palette keeps
    /// the rows whose label or keywords contain the query.
    const MATCHES_QUERY: bool = false;

    /// Called once when the palette opens; start loading in the background here.
    fn opened(&mut self, _cx: &mut Context<Palette<Self>>) {}

    /// Shown in the empty query box.
    fn placeholder(&self) -> SharedString;

    /// The rows to show, best first. `query` matters only with [`Self::MATCHES_QUERY`].
    fn rows(&self, query: &str, cx: &App) -> Vec<PaletteRow<Self::Choice>>;

    /// Shown instead of the list when there is no row.
    fn empty_text(&self) -> &'static str;
}

pub enum PaletteEvent<C> {
    Chosen(C),
    /// Closed without a choice (Escape, or the palette's own cancel).
    Dismissed,
}

pub struct Palette<D: PaletteDelegate> {
    state: Entity<CommandState>,
    delegate: D,
    query: String,
}

impl<D: PaletteDelegate> EventEmitter<PaletteEvent<D::Choice>> for Palette<D> {}

impl<D: PaletteDelegate> Palette<D> {
    pub fn new(mut delegate: D, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = cx.new(|cx| CommandState::new(window, cx));
        delegate.opened(cx);
        Self { state, delegate, query: String::new() }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |state, cx| state.focus(window, cx));
    }

    pub fn delegate_mut(&mut self) -> &mut D {
        &mut self.delegate
    }
}

impl<D: PaletteDelegate> Render for Palette<D> {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (items, choices): (Vec<CommandItem>, Vec<D::Choice>) =
            self.delegate.rows(&self.query, cx).into_iter().map(|row| (row.item, row.choice)).unzip();
        let empty_text = self.delegate.empty_text();

        let weak = cx.weak_entity();
        let (on_query, on_confirm, on_cancel) = (weak.clone(), weak.clone(), weak);
        let mut command = Command::new(&self.state)
            .filterable(!D::MATCHES_QUERY)
            .bordered(false)
            .max_h(D::MAX_HEIGHT)
            .placeholder(self.delegate.placeholder())
            .items(items)
            .empty(move |_, _, _| div().p_3().text_sm().child(empty_text))
            .on_confirm(move |index, _, cx| {
                if let Some(choice) = choices.get(index.row).cloned() {
                    let _ = on_confirm.update(cx, |_, cx| cx.emit(PaletteEvent::Chosen(choice)));
                }
            })
            .on_cancel(move |_, cx| {
                let _ = on_cancel.update(cx, |_, cx| cx.emit(PaletteEvent::Dismissed));
            });
        if D::MATCHES_QUERY {
            command = command.on_query(move |query, _, cx| {
                let _ = on_query.update(cx, |this, cx| {
                    this.query = query.to_string();
                    cx.notify();
                });
            });
        }
        if D::LARGE {
            command = command.large();
        }

        let mut frame = popup::frame(D::ID, cx).w(D::WIDTH);
        if D::SHRINKS_WITH_WINDOW {
            frame = frame.max_w(relative(0.9));
        }
        frame
            // Escape closes at once, as in VS Code (the palette alone would first clear the query).
            .capture_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(PaletteEvent::Dismissed);
                }
            }))
            .child(command)
    }
}
