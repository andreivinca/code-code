//! Hand encoded images to Android without exposing a workspace path or
//! passing image data through Binder.

use super::files;
use gpui::Image;
use std::sync::Arc;

#[derive(Clone, Copy)]
pub enum ImageAction {
    Copy,
    Save,
    Share,
    Open,
}

impl ImageAction {
    pub fn run(self, name: String, image: Arc<Image>) {
        let action = match self {
            Self::Copy => "copy",
            Self::Save => "save",
            Self::Share => "share",
            Self::Open => "open",
        };
        files::export(action, name, image.format().mime_type(), image.format().extension(), image.bytes().to_vec());
    }
}
