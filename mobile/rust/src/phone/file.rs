//! A Git patch, a picture or a read-only file with its preview.

mod preview;

use std::path::Path;
use std::sync::Arc;

use code_code_core::git::DiffRange;
use code_code_core::{document, paths};
use code_code_document_ui::source_editor;
use code_code_remote_client::Session;
use code_code_touch_kit::{TOUCH_TARGET, file_image};
use gpui_kit::assets::IconName;
use gpui_kit::component::diff::{Diff, DiffFile, DiffParseOptions, DiffState};
use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, EventEmitter, Global, Image, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Task, TestSupportExt as _, Window, div, img};
use gpui_material_symbols::Symbol;

use super::navigation::follow_navigation;
use super::{Ask, PhoneScreen, image, ui};
use preview::TextFile;
use crate::machine::Machine;
use crate::phone::colors::Palette;
use crate::tools::{self, FileText, Target};

/// The last choice applies to subsequent diffs while the app is running.
struct ContextLines(u16);
impl Global for ContextLines {}

#[derive(Clone)]
enum Source {
    File(Option<Target>),
    Diff { target: Target, lines: u16, range: Option<DiffRange> },
}

/// A file's screen.
pub(super) struct FileScreen {
    machine: Entity<Machine>,
    source: Source,
    path: String,
    shown: Shown,
    zoom: image::Zoom,
    /// The read of the file, on its way; it stops when the screen goes.
    reading: Option<Task<()>>,
    navigation: Option<Task<()>>,
    position: Option<(usize, usize)>,
}

/// What the screen shows.
enum Shown {
    Loading,
    File(TextFile),
    Image(Arc<Image>),
    Binary { bytes: Arc<[u8]>, error: Option<String> },
    Diff { info: tools::Diff, view: PatchView },
    Failed(String),
}

enum Loaded {
    File(FileText),
    Image(Arc<Image>),
    Binary(Arc<[u8]>),
    Diff(tools::Diff),
}

impl Loaded {
    async fn file(session: Session, target: Option<Target>, path: String) -> anyhow::Result<Self> {
        if document::is_image(Path::new(&path)) {
            let bytes = tools::read_bytes(session, target, &path).await?;
            return Ok(Self::Image(Arc::new(file_image(Path::new(&path), bytes)?)));
        }
        // Prefer the editor's unsaved buffer. The remote text API doesn't
        // distinguish binary data from other errors, so verify the bytes.
        let error = match tools::read_file(session.clone(), target.clone(), path.clone()).await {
            Ok(file) => return Ok(Self::File(file)),
            Err(error) => error,
        };
        match tools::read_bytes(session, target, &path).await {
            Ok(bytes) if document::is_binary(&bytes) => Ok(Self::Binary(bytes.into())),
            Ok(_) => Err(error),
            Err(transfer) => Err(transfer.context(error)),
        }
    }
}

enum PatchView {
    Parsed(Entity<DiffState>),
    Raw(Entity<EditorState>),
}

impl EventEmitter<Ask> for FileScreen {}

impl PhoneScreen for FileScreen {
    fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.navigation = self.target().filter(|_| visible).map(|target| follow_navigation(&self.machine, target.clone(), cx));
    }
}

impl FileScreen {
    /// The file at `path` of `machine`, opened from `target`, read now.
    pub(super) fn new(machine: Entity<Machine>, target: Option<Target>, path: String, position: Option<(usize, usize)>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut screen = Self::open(machine, Source::File(target), path, window, cx);
        screen.position = position;
        screen
    }

    pub(super) fn is_jump(&self) -> bool {
        self.position.is_some()
    }

    pub(super) fn diff(machine: Entity<Machine>, target: Target, path: String, range: Option<DiffRange>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let lines = cx.try_global::<ContextLines>().map_or(3, |choice| choice.0);
        Self::open(machine, Source::Diff { target, lines, range }, path, window, cx)
    }

    fn open(machine: Entity<Machine>, source: Source, path: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut screen = Self { machine, source, path, shown: Shown::Loading, zoom: image::Zoom::default(), reading: None, navigation: None, position: None };
        screen.load(window, cx);
        screen
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.path.clone();
        let source = self.source.clone();
        let reading = self.machine.read(cx).with_session(move |session| async move {
            match source {
                Source::Diff { target, lines, range } => tools::git_diff(session, target, path, lines, range).await.map(Loaded::Diff),
                Source::File(target) => Loaded::file(session, target, path).await,
            }
        });
        // Replacing the task cancels a previous request after rapid taps.
        self.reading = Some(cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.shown = match read {
                    Ok(Loaded::File(file)) => Shown::File(TextFile::new(&this.path, file, this.position, window, cx)),
                    Ok(Loaded::Binary(bytes)) => Shown::Binary { bytes, error: None },
                    Ok(Loaded::Image(image)) => Shown::Image(image),
                    Ok(Loaded::Diff(mut info)) => {
                        let language = document::language_for(Path::new(&this.path));
                        let text = std::mem::take(&mut info.text);
                        let options = DiffParseOptions::new().truncated_hunks(info.truncated);
                        let view = match DiffFile::parse_with(&text, options) {
                            Ok(files) if !files.is_empty() => {
                                let files = files.into_iter().map(|file| file.with_language(language));
                                // Git already selected the context requested by the user.
                                PatchView::Parsed(cx.new(|cx| DiffState::new(files, cx).with_context_lines(None)))
                            }
                            _ => PatchView::Raw(cx.new(|cx| source_editor("diff", text, window, cx))),
                        };
                        Shown::Diff { info, view }
                    }
                    Err(err) => Shown::Failed(format!("{err:#}")),
                };
                this.reading = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Shown::Binary { bytes, error } = &mut self.shown else {
            return;
        };
        *error = None;
        let name = self.path.rsplit(['/', '\\']).next().unwrap_or_default();
        let saving = code_code_touch_kit::save_bytes(name.to_owned(), bytes.clone(), cx);
        cx.spawn(async move |this, cx| {
            if let Err(err) = saving.await {
                let _ = this.update(cx, |this, cx| {
                    if let Shown::Binary { error, .. } = &mut this.shown {
                        *error = Some(format!("Could not save file: {err:#}"));
                        cx.notify();
                    }
                });
            }
        }).detach();
        cx.notify();
    }

    fn target(&self) -> Option<&Target> {
        match &self.source {
            Source::File(target) => target.as_ref(),
            Source::Diff { target, .. } => Some(target),
        }
    }

    fn adjust(&mut self, delta: i16, window: &mut Window, cx: &mut Context<Self>) {
        if let Source::Diff { lines, .. } = &mut self.source {
            *lines = lines.saturating_add_signed(delta);
            cx.set_global(ContextLines(*lines));
            self.load(window, cx);
        }
    }

    fn controls(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        match &self.shown {
            Shown::Image(pic) => {
                let picture = agent_chat_ui::image_preview::Pic::Loaded { image: pic.clone(), name: self.name().to_owned() };
                let zoom = self.zoom.controls(p, cx, |screen| &mut screen.zoom);
                return Some(gpui_kit::component::h_flex().gap_2().child(zoom).child(image::more(picture, p)).into_any_element());
            }
            Shown::File(file) => return file.controls(&self.path, &self.zoom, p, cx),
            _ => {}
        }
        let Source::Diff { lines, .. } = self.source else {
            return None;
        };
        let view = ui::header_button("view-file", IconName::File, "View file", p)
            .disabled(matches!(&self.shown, Shown::Diff { info, .. } if info.deleted))
            .on_click(cx.listener(|this, _, _, cx| {
                let machine = this.machine.read(cx).id().to_owned();
                cx.emit(Ask::File { machine, target: this.target().cloned(), path: this.path.clone() });
            }));
        if matches!(&self.shown, Shown::Diff { info, .. } if info.context_lines.is_none()) {
            return Some(view.into_any_element());
        }
        let less = ui::round_button("context-less", Symbol::REMOVE, "Fewer context lines", p.elevated)
            .size(TOUCH_TARGET).disabled(lines == 0).on_click(cx.listener(|this, _, window, cx| this.adjust(-1, window, cx)));
        let more = ui::round_button("context-more", Symbol::ADD, "More context lines", p.elevated)
            .size(TOUCH_TARGET).disabled(lines == u16::MAX).on_click(cx.listener(|this, _, window, cx| this.adjust(1, window, cx)));
        let count = div().text_color(if self.reading.is_some() {
            p.muted_foreground
        } else {
            p.foreground
        }).child(lines.to_string());
        Some(h_flex().flex_none().gap_2().child(less).child(count).child(more).child(view).into_any_element())
    }

    /// The file's name, after the folder it was opened from when it is in it.
    fn name(&self) -> &str {
        let inside = self.target().and_then(|target| paths::spelled_below(&self.path, &target.dir()));
        inside.unwrap_or(self.path.as_str())
    }
}

fn readonly(editor: &Entity<EditorState>) -> impl IntoElement {
    Editor::new(editor).readonly(true).bordered(false).size_full()
}

impl Render for FileScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let header = ui::header(Some(ui::back(cx)), self.name().to_owned(), self.controls(&p, cx), &p);
        let screen = v_flex().size_full().child(header);
        match &self.shown {
            Shown::Loading => screen.child(ui::note("Loading…", p.muted_foreground, &p)),
            Shown::File(file) => screen.child(file.render(&self.path, &self.zoom, &p, cx)),
            Shown::Image(pic) => screen.child(self.zoom.picture(img(pic.clone()), &p, cx, |screen| &mut screen.zoom)),
            Shown::Binary { bytes, error } => {
                let size = match bytes.len() {
                    n @ 0..1024 => format!("{n} bytes"),
                    n @ 1024..1048576 => format!("{:.1} KiB", n as f64 / 1024.),
                    n => format!("{:.1} MiB", n as f64 / 1048576.),
                };
                let save = ui::main_button("save-file", "Save as…").on_click(cx.listener(|this, _, _, cx| this.save(cx)));
                screen.child(ui::note(format!("Binary file · {size}"), p.muted_foreground, &p))
                    .child(div().px(p.gutter).child(save))
                    .children(error.as_ref().map(|message| ui::note(message.clone(), p.danger, &p)))
            }
            Shown::Diff { info, view } => {
                let warning = info.truncated.then(|| ui::note("Partial diff. Open on desktop to see all changes.", p.warning, &p));
                let update = info.context_lines.is_none().then(|| ui::note("Update code-code on the machine to adjust diff context.", p.muted_foreground, &p));
                let id = SharedString::from(format!("diff-context-{}", info.context_lines.unwrap_or_default()));
                let content = match view {
                    PatchView::Parsed(state) => Diff::new(state).header_visible(false).size_full().border_0().into_any_element(),
                    PatchView::Raw(editor) => readonly(editor).into_any_element(),
                };
                let body = div().id("diff-lines").size_full().child(content).test_support();
                screen.children(update).children(warning).child(div().id(id).flex_1().min_h_0().child(body).test_support())
            }
            Shown::Failed(why) => screen.child(ui::note(why.clone(), p.danger, &p)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{Modifiers, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext, TouchPhase, point, px};

    struct Viewer(Entity<EditorState>);

    impl Render for Viewer {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(readonly(&self.0))
        }
    }

    #[gpui_kit::test]
    fn the_readonly_source_editor_keeps_its_language_and_scrolls_on_both_axes(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let code = format!("fn main() {{}} // {}\n", "wide".repeat(150)).repeat(120);
            Viewer(cx.new(|cx| source_editor("rust", code, window, cx)))
        });
        cx.run_until_parked();
        let editor = view.read_with(cx, |view, _| view.0.clone());
        editor.read_with(cx, |editor, _| {
            assert!(!editor.is_editable());
            assert_eq!(editor.language_name().as_ref(), "rust");
        });
        for (x, y) in [(-120., 0.), (0., -120.)] {
            for phase in [TouchPhase::Started, TouchPhase::Moved, TouchPhase::Ended] {
                cx.simulate_event(ScrollEvent {
                    position: point(px(150.), px(150.)),
                    delta: ScrollDelta::Pixels(if phase == TouchPhase::Moved {
                        point(px(x), px(y))
                    } else {
                        point(px(0.), px(0.))
                    }),
                    modifiers: Modifiers::none(),
                    touch_phase: phase,
                    source: ScrollSource::Touch,
                });
                cx.run_until_parked();
            }
            let offset = editor.read_with(cx, |editor, _| editor.scroll_offset());
            assert!(offset.x < px(0.));
            if y != 0. {
                assert!(offset.y < px(0.));
            }
        }
    }
}
