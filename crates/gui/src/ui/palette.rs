//! A palette: a query box over a list of rows, floating over the window. Go to
//! File and the command palette are palettes.
//!
//! The palette draws the box and handles the keys. What it lists, and what choosing
//! a row means, comes from its [`PaletteDelegate`]. A palette without a list is
//! only its query box, as a question to type the answer to (ssh's password).

use gpui_kit::component::command::{Command, CommandItem, CommandState};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Size, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::popup;

/// One row of a palette, and what choosing it yields.
pub struct PaletteRow<C> {
    pub item: CommandItem,
    pub choice: C,
}

/// How big a palette is, and how it fits the window.
pub struct PaletteLayout {
    pub width: Pixels,
    /// The list scrolls past this height.
    pub max_height: Pixels,
    /// A larger query box and rows.
    pub large: bool,
    /// Narrower than [`Self::width`] in a window too small for it (for palettes
    /// shown across the window).
    pub shrinks_with_window: bool,
}

impl PaletteLayout {
    pub(crate) fn frame(&self, id: &'static str, cx: &App) -> Stateful<Div> {
        popup::frame(id, cx).w(self.width).when(self.shrinks_with_window, |frame| frame.max_w(relative(0.9)))
    }

    /// The layout of the palettes shown across the window (Go to File, the commands).
    pub const ACROSS_WINDOW: Self = Self { width: px(640.), max_height: px(420.), large: true, shrinks_with_window: true };
}

/// The contents of a [`Palette`].
pub trait PaletteDelegate: Sized + 'static {
    /// What choosing a row yields.
    type Choice: Clone + 'static;

    /// The element id of the palette.
    const ID: &'static str;
    /// How big the palette is, and how it fits the window.
    const LAYOUT: PaletteLayout = PaletteLayout::ACROSS_WINDOW;
    /// Whether [`Self::rows`] matches the query itself. Otherwise the palette keeps
    /// the rows whose label or keywords contain the query.
    const MATCHES_QUERY: bool = false;

    /// Called once when the palette opens; start loading in the background here.
    fn opened(&mut self, _cx: &mut Context<Palette<Self>>) {}

    /// Shown in the empty query box.
    fn placeholder(&self) -> SharedString;

    /// What the query box starts with, to edit; selected in a palette without a list, so that
    /// typing replaces it.
    fn query(&self) -> SharedString {
        SharedString::default()
    }

    /// Shown over the query box: what the palette is for.
    fn title(&self) -> Option<SharedString> {
        None
    }

    /// The rows to show, best first. `query` matters only with [`Self::MATCHES_QUERY`].
    fn rows(&self, query: &str, cx: &App) -> Vec<PaletteRow<Self::Choice>>;

    /// Shown instead of the list when there is no row.
    fn empty_text(&self) -> &'static str;

    /// Whether rows are listed under the query box. Without a list the palette is
    /// only the box, and Enter answers with what is typed ([`Self::typed`]).
    fn lists(&self) -> bool {
        true
    }

    /// Whether what is typed is hidden, as a password is.
    fn secret(&self) -> bool {
        false
    }

    /// Drawn before the query box of a palette without a list.
    fn icon(&self) -> Icon {
        Icon::new(match self.secret() {
            true => IconName::EyeOff,
            false => IconName::Search,
        })
    }

    /// What Enter on the typed `text` yields in a palette without a list; `None`
    /// keeps the palette open.
    fn typed(&self, _text: &str) -> Option<Self::Choice> {
        None
    }
}

pub enum PaletteEvent<C> {
    Chosen(C),
    /// Closed without a choice (Escape, or the palette's own cancel).
    Dismissed,
}

pub struct Palette<D: PaletteDelegate> {
    state: Entity<CommandState>,
    /// The query box of a palette without a list; the list's box is the `state`'s own.
    prompt: Entity<InputState>,
    delegate: D,
    query: String,
    _subscription: Subscription,
}

impl<D: PaletteDelegate> EventEmitter<PaletteEvent<D::Choice>> for Palette<D> {}

impl<D: PaletteDelegate> Focusable for Palette<D> {
    /// The query box, where the user types.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.delegate.lists() {
            true => self.state.focus_handle(cx),
            false => self.prompt.focus_handle(cx),
        }
    }
}

impl<D: PaletteDelegate> Palette<D> {
    pub fn new(mut delegate: D, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = cx.new(|cx| CommandState::new(window, cx));
        let query = delegate.query();
        let prompt = cx.new(|cx| {
            let mut prompt = InputState::new(window, cx).masked(delegate.secret()).placeholder(delegate.placeholder()).default_value(query.clone());
            prompt.set_selected_range(0..query.len(), cx);
            prompt
        });
        let subscription = cx.subscribe_in(&prompt, window, |this, prompt, event: &InputEvent, _, cx| {
            if let InputEvent::PressEnter { .. } = event {
                let typed = this.delegate.typed(&prompt.read(cx).unmask_value());
                if let Some(choice) = typed {
                    cx.emit(PaletteEvent::Chosen(choice));
                }
            }
        });
        state.update(cx, |state, cx| state.set_query(query.clone(), window, cx));
        delegate.opened(cx);
        Self { state, prompt, delegate, query: query.to_string(), _subscription: subscription }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus_handle(cx).focus(window, cx);
    }

    pub fn delegate_mut(&mut self) -> &mut D {
        &mut self.delegate
    }
}

impl<D: PaletteDelegate> Palette<D> {
    fn size() -> Size {
        match D::LAYOUT.large {
            true => Size::Large,
            false => Size::Medium,
        }
    }

    /// The list under the query box, with the box itself.
    fn render_list(&self, cx: &mut Context<Self>) -> Command {
        let (items, choices): (Vec<CommandItem>, Vec<D::Choice>) =
            self.delegate.rows(&self.query, cx).into_iter().map(|row| (row.item, row.choice)).unzip();
        let empty_text = self.delegate.empty_text();

        let weak = cx.weak_entity();
        let (on_query, on_confirm, on_cancel) = (weak.clone(), weak.clone(), weak);
        let mut command = Command::new(&self.state)
            .filterable(!D::MATCHES_QUERY)
            .bordered(false)
            .max_h(D::LAYOUT.max_height)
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
        command.with_size(Self::size())
    }

    /// The query box alone, drawn as the list's own box is (gpui-kit's `Command`).
    fn render_prompt(&self, cx: &mut Context<Self>) -> Div {
        div().flex_none().px_3().child(
            Input::new(&self.prompt)
                .with_size(Self::size())
                .prefix(self.delegate.icon().text_color(cx.theme().muted_foreground))
                .appearance(false)
                .p_0(),
        )
    }
}

impl<D: PaletteDelegate> Render for Palette<D> {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        D::LAYOUT.frame(D::ID, cx)
            .test_support()
            // Escape closes at once, as in VS Code (the palette alone would first clear the query).
            .capture_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(PaletteEvent::Dismissed);
                }
            }))
            .children(self.delegate.title().map(|title| div().px_3().pt_1().pb_1p5().text_xs().text_color(cx.theme().muted_foreground).child(title)))
            .map(|frame| match self.delegate.lists() {
                true => frame.child(self.render_list(cx)),
                false => frame.child(self.render_prompt(cx)),
            })
    }
}
