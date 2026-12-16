//! The fonts the phone carries (all OFL-1.1, see `fonts/`). A phone has its
//! own interface font (Roboto, San Francisco) but none of the families GPUI
//! falls back to by name, and GPUI stops the app on the first text whose
//! family and fallbacks are all missing. So the app brings IBM Plex Sans, the
//! first of those fallbacks (`.ZedSans`), and JetBrains Mono for code, as the
//! chat's web client does.

use std::borrow::Cow;

use gpui_kit::App;

/// The family of code, file contents and commands.
pub const MONO: &str = "JetBrains Mono";

/// Add the carried fonts to `cx`'s text system. Call before `gpui_kit::init`,
/// whose theme looks fonts up.
///
/// # Panics
///
/// If a carried font isn't a font file, which no build of the app ships.
pub fn add(cx: &mut App) {
    macro_rules! font {
        ($file:literal) => {
            Cow::Borrowed(include_bytes!(concat!("../fonts/", $file)).as_slice())
        };
    }
    let fonts = vec![
        font!("IBMPlexSans-Regular.ttf"),
        font!("JetBrainsMono-Regular.ttf"),
        font!("JetBrainsMono-Bold.ttf"),
        font!("JetBrainsMono-Italic.ttf"),
    ];
    cx.text_system().add_fonts(fonts).expect("the app carries valid font files");
}
