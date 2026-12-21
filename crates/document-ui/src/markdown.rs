//! Markdown navigation and inline pictures in the document's own workspace.

use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use code_code_core::document::{self, MarkdownLink};
use code_code_core::paths;
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::{App, Asset, Context, Entity, EntityId, Image, ImageSource, RenderImage, Styled as _, WeakEntity, Window};

/// The only operations that depend on the window, machine or worktree.
pub trait Host: Sized + 'static {
    /// Open a file in the same workspace as the document.
    fn open_link(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>);

    /// Start a read on the owning machine. Decoding runs off the UI thread.
    fn read_picture(&self, path: PathBuf, cx: &App) -> impl Future<Output = anyhow::Result<Image>> + Send + 'static + use<Self>;
}

/// Selectable, scrollable content with the same link handling on both clients.
pub fn render<H: Host>(document: &Path, state: &Entity<TextViewState>, cx: &mut Context<H>) -> TextView {
    let path = document.to_path_buf();
    let images = path.clone();
    let host = cx.weak_entity();
    let reader = host.clone();
    let id = state.entity_id();
    TextView::new(state)
        .scrollable(true)
        .selectable(true)
        .size_full()
        .on_link_click(move |url, _, window, cx| match document::markdown_link(url) {
            MarkdownLink::Outside => cx.open_url(url),
            MarkdownLink::File(link) => {
                let file = resolve(&path, link);
                let _ = host.update(cx, |host, cx| host.open_link(file, window, cx));
            }
            MarkdownLink::Nowhere => {}
        })
        .image_source(move |uri| match document::markdown_link(uri.as_ref()) {
            MarkdownLink::File(link) if inline_image(link) => {
                let source = (reader.clone(), id, resolve(&images, link));
                ImageSource::Custom(Arc::new(move |window, cx| {
                    window.use_asset::<InlineImage<H>>(&source, cx).map(|result| result.map_err(Into::into))
                }))
            }
            MarkdownLink::Outside => ImageSource::from(uri.clone()),
            _ => ImageSource::Custom(Arc::new(|_, _| None)),
        })
}

/// A Windows document can be viewed from a Unix device and vice versa.
fn resolve(document: &Path, link: &str) -> PathBuf {
    if let Some(path) = document.to_str()
        && !path.starts_with('/')
        && path.contains('\\')
        && let Some(at) = path.rfind(['/', '\\'])
    {
        return paths::spelled_join(&path[..=at], link).into();
    }
    document.parent().unwrap_or(Path::new("")).join(link)
}

/// Only relative image references below the document's folder load automatically.
fn inline_image(link: &str) -> bool {
    let path = Path::new(link);
    !link.starts_with(['/', '\\']) && !link.split(['/', '\\']).any(|part| part == "..") && (document::is_image(path) || document::is_svg(path))
}

/// Cache visible images per Markdown document without keeping its window alive.
struct InlineImage<H>(PhantomData<H>);

impl<H: Host> Asset for InlineImage<H> {
    type Source = (WeakEntity<H>, EntityId, PathBuf);
    type Output = Result<Arc<RenderImage>, Arc<anyhow::Error>>;

    fn load((host, _, path): Self::Source, cx: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        let renderer = cx.svg_renderer();
        let reading = host.read_with(cx, |host, cx| host.read_picture(path, cx));
        async move {
            let image = reading?.await?;
            Ok(image.to_image_data(renderer)?)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_links_resolve_on_the_machine_and_only_child_pictures_load_automatically() {
        assert_eq!(resolve(Path::new("/repo/docs/intro.md"), "../guide.md"), Path::new("/repo/docs/../guide.md"));
        assert_eq!(resolve(Path::new(r"C:\docs\a.md"), "pic.png"), Path::new(r"C:\docs\pic.png"));
        assert_eq!(resolve(Path::new(r"C:\a.md"), "pic.png"), Path::new(r"C:\pic.png"));
        assert!(inline_image("icons/preview.svg"));
        assert!(!inline_image("/private.png"));
        assert!(!inline_image(r"..\private.png"));
        assert!(!inline_image("text.md"));
    }
}
