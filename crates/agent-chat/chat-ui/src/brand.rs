// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf: crates/loft-ui/src/brand.rs, and changed: without the Agentloft app icon and the generic one of unknown agents.
//! The agents' logos.

use crate::theme::Palette;
use gpui_kit::{AnyElement, Image, ImageFormat, IntoElement, Pixels, Styled as _, img, rgb, svg};
use loft_protocol::HarnessId;
use std::sync::{Arc, OnceLock};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// An agent's logo in its brand colour (monochrome marks follow the text
/// colour); `None` for an agent whose logo isn't known.
pub fn agent_logo(harness: &str, size: Pixels, p: &Palette) -> Option<AnyElement> {
    let (path, color) = match harness {
        HarnessId::CLAUDE => ("brand/claude.svg", rgb(0xD97757).into()),
        HarnessId::CODEX => ("brand/openai.svg", p.foreground),
        HarnessId::OPENCODE => ("brand/opencode.svg", p.foreground),
        HarnessId::KIRO => ("brand/kiro.svg", p.foreground),
        crate::workspace::COPILOT => ("brand/githubcopilot.svg", p.foreground),
        HarnessId::ANTIGRAVITY => {
            static LOGO: OnceLock<Arc<Image>> = OnceLock::new();
            let logo = LOGO.get_or_init(|| {
                Arc::new(Image::from_bytes(
                    ImageFormat::Png,
                    include_bytes!("../assets/brand/antigravity.png").to_vec(),
                ))
            });
            return Some(img(logo.clone())
                .size(size)
                .flex_shrink_0()
                .into_any_element());
        }
        _ => return None,
    };
    Some(svg()
        .path(path)
        .size(size)
        .flex_shrink_0()
        .text_color(color)
        .into_any_element())
}
