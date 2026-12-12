//! The palette a remote plugin's flow runs in ("Add Remote code-code Machine..."):
//! one [`Pick`] of the flow at a time, like VS Code's Remote-SSH prompts.
//!
//! The rows are the pick's. The query box starts with the pick's own text (a folder's
//! path, as in VS Code's remote Open Folder); typing after it keeps the rows whose
//! label contains what is typed and, when the pick takes typed text, offers the query
//! itself as a row. While the flow works on an answer the palette shows what it is
//! doing instead.

use gpui_kit::component::command::CommandItem;
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::*;

use code_code_core::plugin::remote::{FlowAnswer, Pick};

use crate::ui::palette::{PaletteDelegate, PaletteRow};

/// The contents of a flow's palette; choosing a row yields the answer to the pick.
pub struct FlowPalette {
    shown: Shown,
}

/// What the palette shows.
enum Shown {
    Pick(Pick),
    /// The flow works on an answer; the text says what it does ("Connecting...").
    Working(String),
}

impl FlowPalette {
    /// Ask `pick`.
    pub fn pick(pick: Pick) -> Self {
        Self { shown: Shown::Pick(pick) }
    }

    /// Show `text` while the flow works.
    pub fn working(text: impl Into<String>) -> Self {
        Self { shown: Shown::Working(text.into()) }
    }
}

impl PaletteDelegate for FlowPalette {
    type Choice = FlowAnswer;

    const ID: &'static str = "flow-palette";
    const WIDTH: Pixels = px(640.);
    const MAX_HEIGHT: Pixels = px(420.);
    const LARGE: bool = true;
    const SHRINKS_WITH_WINDOW: bool = true;
    const MATCHES_QUERY: bool = true;

    fn placeholder(&self) -> SharedString {
        match &self.shown {
            Shown::Pick(pick) => pick.placeholder.clone().into(),
            Shown::Working(text) => text.clone().into(),
        }
    }

    fn query(&self) -> SharedString {
        match &self.shown {
            Shown::Pick(pick) => pick.query.clone().into(),
            Shown::Working(_) => SharedString::default(),
        }
    }

    fn title(&self) -> Option<SharedString> {
        match &self.shown {
            Shown::Pick(pick) => pick.title.clone().map(Into::into),
            Shown::Working(_) => None,
        }
    }

    /// The rows whose label has what is typed after the pick's own query; none when
    /// that query was edited. Then the typed text itself, when the pick takes it.
    fn rows(&self, query: &str, cx: &App) -> Vec<PaletteRow<FlowAnswer>> {
        let Shown::Pick(pick) = &self.shown else {
            return Vec::new();
        };
        let (foreground, muted) = (cx.theme().foreground, cx.theme().muted_foreground);
        let narrowed = query.strip_prefix(pick.query.as_str()).map(str::to_lowercase);
        let typed = pick.typed.as_ref().filter(|_| query != pick.query && !query.is_empty()).map(|template| {
            let label: SharedString = template.replace("{}", query).into();
            let item = CommandItem::new().label(label.clone()).child(move |_, _| div().text_color(foreground).child(label.clone()));
            PaletteRow { item, choice: FlowAnswer::Typed(query.to_string()) }
        });
        let matches = |label: &str| narrowed.as_ref().is_some_and(|narrowed| label.to_lowercase().contains(narrowed));
        let items = pick.items.iter().enumerate().filter(|(_, item)| matches(&item.label)).map(|(ix, item)| {
            let (label, detail): (SharedString, SharedString) = (item.label.clone().into(), item.detail.clone().into());
            let row = CommandItem::new().label(label.clone()).child(move |_, _| {
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(div().text_color(foreground).child(label.clone()))
                    .child(div().text_sm().text_color(muted).truncate().child(detail.clone()))
            });
            PaletteRow { item: row, choice: FlowAnswer::Item(ix) }
        });
        items.chain(typed).collect()
    }

    fn empty_text(&self) -> &'static str {
        match &self.shown {
            Shown::Pick(pick) if pick.items.is_empty() => "Type it, then press Enter",
            Shown::Pick(_) => "Nothing matches",
            Shown::Working(_) => "Working...",
        }
    }
}
