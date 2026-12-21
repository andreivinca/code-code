//! A rendered text document, kept while the user looks at its source.

use std::path::Path;
use std::sync::Arc;

use code_code_core::document::{self, PreviewKind};
use code_code_core::workspace::FileView;
use gpui_kit::component::text::TextViewState;
use gpui_kit::{App, AppContext as _, Entity, FocusHandle, Hsla, Image, ImageFormat, Img, InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, Styled as _, StyledImage as _, TestSupportExt as _, div};

/// The view selected for a document and the last revision rendered.
#[derive(Default)]
pub struct FilePreview {
    view: Option<FileView>,
    cached: Option<(u64, Preview)>,
}

/// A Markdown document keeps selection and scroll state. SVG keeps its image.
pub enum Preview {
    Markdown(Entity<TextViewState>),
    Svg(Arc<Image>),
}

impl FilePreview {
    /// A snapshot of a file, initially shown as the desktop workspace opens it.
    pub fn new(path: &Path, text: &str, cx: &mut App) -> Self {
        let mut preview = Self::default();
        preview.sync(path, FileView::initial(path), text, 0, cx);
        preview
    }

    /// The selection of the Source / Preview switch, absent for plain text.
    pub fn view(&self) -> Option<FileView> {
        self.view
    }

    /// Switch sides of an immutable snapshot without rebuilding its contents.
    pub fn toggle(&mut self) {
        if self.cached.is_some() {
            self.view = self.view.map(FileView::toggled);
        }
    }

    /// The preview currently visible in place of the editor.
    pub fn shown(&self) -> Option<&Preview> {
        self.cached.as_ref().filter(|_| self.view == Some(FileView::Preview)).map(|(_, preview)| preview)
    }

    /// Follow the workspace's selection and text revision. While the editor is
    /// visible, defer rendering edits until the user returns to the preview.
    pub fn sync(&mut self, path: &Path, view: Option<FileView>, text: &str, revision: u64, cx: &mut App) {
        self.view = view;
        match view {
            None => self.cached = None,
            Some(FileView::Source) => {}
            Some(FileView::Preview) => match (document::preview_kind(path), &mut self.cached) {
                (Some(PreviewKind::Markdown), Some((old, Preview::Markdown(state)))) => {
                    if *old != revision {
                        state.update(cx, |state, cx| state.set_text(text, cx));
                        *old = revision;
                    }
                }
                (Some(PreviewKind::Markdown), _) => {
                    let state = cx.new(|cx| TextViewState::markdown(text, cx));
                    self.cached = Some((revision, Preview::Markdown(state)));
                }
                (Some(PreviewKind::Svg), Some((old, Preview::Svg(_)))) if *old == revision => {}
                (Some(PreviewKind::Svg), _) => {
                    let image = Image::from_bytes(ImageFormat::Svg, text.as_bytes().to_vec());
                    self.cached = Some((revision, Preview::Svg(Arc::new(image))));
                }
                (None, _) => self.cached = None,
            },
        }
    }
}

impl Preview {
    /// The Markdown text can take keyboard focus. A picture has no caret.
    pub fn focus_handle(&self, cx: &App) -> Option<FocusHandle> {
        match self {
            Self::Markdown(state) => Some(state.read(cx).focus_handle().clone()),
            Self::Svg(_) => None,
        }
    }
}

/// Render at the caller's fit policy and report invalid image data in place.
pub fn picture(image: Img, fit: ObjectFit, color: Hsla) -> impl IntoElement {
    image.id("document-image").size_full().object_fit(fit)
        .with_fallback(move || div().id("image-error").text_color(color).child("Cannot display this image.").test_support().into_any_element())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;

    #[gpui_kit::test]
    fn a_snapshot_keeps_its_renderer_when_switching_sides(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            let mut file = FilePreview::new(Path::new("README.MD"), "# Title", cx);
            let Some(Preview::Markdown(state)) = file.shown() else {
                panic!("Markdown should open rendered");
            };
            let id = state.entity_id();
            file.toggle();
            assert_eq!(file.view(), Some(FileView::Source));
            assert!(file.shown().is_none());
            file.toggle();
            assert!(matches!(file.shown(), Some(Preview::Markdown(state)) if state.entity_id() == id));
        });
    }

    #[gpui_kit::test]
    fn source_edits_and_file_renames_update_the_next_preview(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            let path = Path::new("diagram.svg");
            let mut file = FilePreview::new(path, "<svg/>", cx);
            let Some(Preview::Svg(image)) = file.shown() else {
                panic!("SVG should open rendered");
            };
            let original = image.clone();
            file.sync(path, Some(FileView::Preview), "<svg/>", 0, cx);
            assert!(matches!(file.shown(), Some(Preview::Svg(image)) if Arc::ptr_eq(image, &original)));
            let text = "<svg><rect/></svg>";
            file.sync(path, Some(FileView::Source), text, 1, cx);
            assert!(file.shown().is_none());
            file.sync(path, Some(FileView::Preview), text, 1, cx);
            assert!(matches!(file.shown(), Some(Preview::Svg(image)) if image.bytes() == text.as_bytes()));
            file.sync(Path::new("diagram.md"), Some(FileView::Preview), text, 1, cx);
            assert!(matches!(file.shown(), Some(Preview::Markdown(_))));
            file.sync(Path::new("diagram.txt"), None, text, 1, cx);
            assert!(file.shown().is_none());
            assert_eq!(file.view(), None);
        });
    }
}
