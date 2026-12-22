//! Phone navigation, toolbar and read-only source for the shared document viewer.

use std::path::{Path, PathBuf};

use code_code_core::document;
use code_code_core::workspace::FileView;
use code_code_document_ui::{FilePreview, Preview, markdown, source_editor};
use code_code_remote_client::Session;
use code_code_touch_kit::file_image;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::EditorState;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{AnyElement, App, AppContext as _, Context, Entity, Image, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, TestSupportExt as _, Window, div, img};

use super::{Ask, FileScreen, Palette, Shown, image, readonly, ui};
use crate::tools::{self, FileText, Target};

/// One read of the machine's editor supplies both source and preview.
pub(super) struct TextFile {
    editor: Entity<EditorState>,
    unsaved: bool,
    preview: FilePreview,
    browser_error: Option<String>,
}

/// A Markdown image reference on the same machine.
async fn inline_image(session: Session, target: Option<Target>, path: String) -> anyhow::Result<Image> {
    let bytes = tools::inline_image(session, target, path.clone()).await?;
    file_image(Path::new(&path), bytes)
}

impl TextFile {
    pub(super) fn new(path: &str, file: FileText, position: Option<(usize, usize)>, window: &mut Window, cx: &mut Context<FileScreen>) -> Self {
        let path = Path::new(path);
        let mut preview = FilePreview::new(path, &file.text, cx);
        let editor = cx.new(|cx| source_editor(document::language_for(path), file.text, window, cx));
        if let Some((line, column)) = position {
            if preview.view() == Some(FileView::Preview) {
                preview.toggle();
            }
            editor.update(cx, |state, cx| {
                let mut pos = state.cursor_position();
                pos.line = line.saturating_sub(1) as u32;
                pos.character = column.saturating_sub(1) as u32;
                state.set_readonly(true, cx);
                state.set_cursor_position(pos, window, cx);
            });
        }
        Self { editor, unsaved: file.unsaved, preview, browser_error: None }
    }

    pub(super) fn controls(&self, path: &str, zoom: &image::Zoom, p: &Palette, cx: &mut Context<FileScreen>) -> Option<AnyElement> {
        let button = match self.preview.view() {
            None if document::is_web_page(Path::new(path)) => {
                let open = ui::header_button("file-browser", IconName::ExternalLink, "Open in browser", p)
                    .on_click(cx.listener(|screen, _, _, cx| screen.open_page(cx)));
                return Some(open.into_any_element());
            }
            None => return None,
            Some(FileView::Source) => ui::header_button("file-preview", IconName::Eye, "Show preview", p),
            Some(FileView::Preview) => ui::header_button("file-source", IconName::Code, "Show source", p),
        };
        let button = button.on_click(cx.listener(|screen, _, _, cx| {
            if let Shown::File(file) = &mut screen.shown {
                file.preview.toggle();
                cx.notify();
            }
        }));
        if matches!(self.preview.shown(), Some(Preview::Svg(_))) {
            let controls = zoom.controls(p, cx, |screen| &mut screen.zoom);
            return Some(h_flex().flex_none().gap_2().child(controls).child(button).into_any_element());
        }
        Some(button.into_any_element())
    }

    pub(super) fn render(&self, path: &str, zoom: &image::Zoom, p: &Palette, cx: &mut Context<FileScreen>) -> impl IntoElement {
        let mut body = v_flex().flex_1().min_h_0();
        if self.unsaved {
            body = body.child(ui::note("Not saved on the machine yet: this is what its editor holds.", p.warning, p));
        }
        if let Some(error) = &self.browser_error {
            body = body.child(ui::note(error.clone(), p.danger, p));
        }
        match self.preview.shown() {
            Some(Preview::Markdown(state)) => {
                let text = markdown::render(Path::new(path), state, cx).px_4().py_3();
                body.child(div().id("file-markdown").flex_1().min_h_0().child(text).test_support())
            }
            Some(Preview::Svg(pic)) => body.child(zoom.picture(img(pic.clone()), p, cx, |screen| &mut screen.zoom)),
            None => body.child(div().id("file-lines").flex_1().min_h_0().child(readonly(&self.editor)).test_support()),
        }
    }
}

impl FileScreen {
    #[cfg(test)]
    pub(in crate::phone) fn cursor(&self, cx: &App) -> (u32, u32) {
        let Shown::File(file) = &self.shown else {
            panic!("no source editor")
        };
        let pos = file.editor.read(cx).cursor_position();
        (pos.line, pos.character)
    }

    /// Serve the current editor contents on loopback only on a deliberate tap.
    fn open_page(&mut self, cx: &mut Context<Self>) {
        let Shown::File(file) = &mut self.shown else {
            return;
        };
        let key = format!("file/{}/{}", self.machine.read(cx).profile().id, self.path);
        file.browser_error = match crate::page_server::serve(&key, file.editor.read(cx).value().to_string(), cx) {
            Ok(url) => {
                cx.open_url(&url);
                None
            }
            Err(err) => Some(format!("Could not open this page: {err:#}")),
        };
        cx.notify();
    }
}

impl markdown::Host for FileScreen {
    fn open_link(&mut self, path: PathBuf, _: &mut Window, cx: &mut Context<Self>) {
        let machine = self.machine.read(cx).profile().id.clone();
        cx.emit(Ask::File { machine, target: self.target().cloned(), path: path.to_string_lossy().into_owned() });
    }

    fn read_picture(&self, path: PathBuf, cx: &App) -> impl Future<Output = anyhow::Result<Image>> + Send + 'static + use<> {
        let target = self.target().cloned();
        self.machine.read(cx).with_session(move |session| inline_image(session, target, path.to_string_lossy().into_owned()))
    }
}
