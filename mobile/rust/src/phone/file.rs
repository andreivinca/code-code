//! A file of a project, read only, with its line numbers: its first
//! [`crate::tools::FILE_LINES`] lines as the machine's editor has them.

use code_code_core::paths;
use code_code_core::plugin::remote::RemoteProjectInfo;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Task, TestSupportExt as _, Window, div};

use super::{Ask, PhoneScreen, ui};
use crate::machine::Machine;
use crate::phone::colors::Palette;
use crate::tools::{self, FileText};

/// A file's screen.
pub(super) struct FileScreen {
    /// The project it was opened from, if any.
    project: Option<RemoteProjectInfo>,
    path: String,
    shown: Shown,
    /// The read of the file, on its way; it stops when the screen goes.
    _reading: Task<()>,
}

/// What the screen shows.
enum Shown {
    Loading,
    File(FileText),
    Failed(String),
}

impl EventEmitter<Ask> for FileScreen {}

impl PhoneScreen for FileScreen {}

impl FileScreen {
    /// The file at `path` of `machine`, opened from `project`, read now.
    pub(super) fn new(machine: Entity<Machine>, project: Option<RemoteProjectInfo>, path: String, cx: &mut Context<Self>) -> Self {
        let (from, file) = (project.as_ref().map(|project| project.path.clone()), path.clone());
        let reading = machine.read(cx).with_session(move |session| tools::read_file(session, from, file));
        let reading = cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                this.shown = match read {
                    Ok(file) => Shown::File(file),
                    Err(err) => Shown::Failed(format!("{err:#}")),
                };
                cx.notify();
            });
        });
        Self { project, path, shown: Shown::Loading, _reading: reading }
    }

    /// The file's name, after the project's folder when it is in it.
    fn name(&self) -> &str {
        let inside = self.project.as_ref().and_then(|project| paths::spelled_below(&self.path, &project.dir.to_string_lossy()));
        inside.unwrap_or(self.path.as_str())
    }
}

/// The lines of `file`, each after its number.
fn lines(file: &FileText, p: &Palette) -> impl IntoElement {
    let width = (file.start_line + file.text.lines().count()).to_string().len();
    let rows = file.text.lines().enumerate().map(|(ix, line)| {
        h_flex()
            .gap_3()
            .child(div().flex_none().text_color(p.faint_foreground).child(format!("{:>width$}", file.start_line + ix)))
            .child(div().whitespace_nowrap().child(line.to_owned()))
    });
    v_flex().id("file-lines").px(p.gutter).py_2().font_family(p.mono.clone()).text_size(p.mono_size).children(rows).test_support()
}

impl Render for FileScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let body = match &self.shown {
            Shown::Loading => ui::note("Loading…", p.muted_foreground, &p).into_any_element(),
            Shown::File(file) => {
                let shown = file.text.lines().count();
                let notes = [
                    file.unsaved.then(|| ui::note("Not saved on the machine yet: this is what its editor holds.", p.warning, &p)),
                    (file.total_lines > shown).then(|| ui::note(format!("The first {shown} lines of {}.", file.total_lines), p.muted_foreground, &p)),
                ];
                v_flex().children(notes.into_iter().flatten()).child(lines(file, &p)).into_any_element()
            }
            Shown::Failed(why) => ui::note(why.clone(), p.danger, &p).into_any_element(),
        };
        let header = ui::header(Some(ui::back(cx)), self.name().to_owned(), None, &p);
        ui::screen("file", header, body)
    }
}
