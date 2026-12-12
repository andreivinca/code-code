//! A plugin's question to the user (ssh's password prompt) as a palette without a
//! list: the palette's query box, typed hidden for a secret, with the question as
//! its placeholder. Enter answers with what is typed.

use code_code_core::events::Question;
use gpui_kit::*;

use crate::ui::palette::{PaletteDelegate, PaletteRow};

/// The contents of a question's palette; Enter yields the typed answer.
pub struct QuestionPalette {
    /// What is asked, as the asker put it ("me@machine's password:").
    prompt: SharedString,
    secret: bool,
}

impl QuestionPalette {
    pub fn new(question: &Question) -> Self {
        Self { prompt: question.prompt.trim().to_string().into(), secret: question.secret }
    }
}

impl PaletteDelegate for QuestionPalette {
    type Choice = String;

    const ID: &'static str = "question-palette";
    const WIDTH: Pixels = px(640.);
    const MAX_HEIGHT: Pixels = px(420.);
    const LARGE: bool = true;
    const SHRINKS_WITH_WINDOW: bool = true;

    fn placeholder(&self) -> SharedString {
        self.prompt.clone()
    }

    fn rows(&self, _: &str, _: &App) -> Vec<PaletteRow<String>> {
        Vec::new()
    }

    fn empty_text(&self) -> &'static str {
        ""
    }

    fn lists(&self) -> bool {
        false
    }

    fn secret(&self) -> bool {
        self.secret
    }

    fn typed(&self, text: &str) -> Option<String> {
        Some(text.to_string())
    }
}
