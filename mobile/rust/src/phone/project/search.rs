//! A project's Search page: text in its files, as the desktop's Search panel
//! finds it, sought with the Search button beside the query, the keyboard's
//! Search key or Enter. A match opens its file in the file viewer.

use agent_chat_ui::theme::Palette;
use code_code_core::plugin::remote::RemoteProjectInfo;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, Task, Window, div};

use crate::keyboard::{self, Field, Followed};
use crate::machine::Machine;
use crate::phone::{Ask, ui};
use crate::tools::{self, Found};

/// The project's search.
pub(super) struct SearchView {
    machine: Entity<Machine>,
    project: RemoteProjectInfo,
    query: Entity<InputState>,
    shown: Shown,
    /// The search on its way; a new one replaces it.
    searching: Option<Task<()>>,
    _enter: Subscription,
    _keyboard: Followed,
}

/// What the page shows under the query.
enum Shown {
    Nothing,
    Searching,
    Found(Found),
    Failed(String),
}

impl EventEmitter<Ask> for SearchView {}

impl SearchView {
    pub(super) fn new(machine: Entity<Machine>, project: RemoteProjectInfo, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search in the project's files"));
        let enter = cx.subscribe(&query, |this, _, event: &InputEvent, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.search(cx);
            }
        });
        let keyboard = keyboard::follow(&query, Field::Search, window, cx);
        Self { machine, project, query, shown: Shown::Nothing, searching: None, _enter: enter, _keyboard: keyboard }
    }

    /// The page is shown: the keyboard comes up in the query, the first time.
    pub(super) fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Shown::Nothing = self.shown {
            self.query.update(cx, |query, cx| query.focus(window, cx));
        }
    }

    /// Seek the query in the project's files.
    fn search(&mut self, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value().trim().to_owned();
        if query.is_empty() {
            return;
        }
        self.shown = Shown::Searching;
        let project = self.project.path.clone();
        let searching = self.machine.read(cx).with_session(move |session| tools::search_files(session, project, query));
        self.searching = Some(cx.spawn(async move |this, cx| {
            let found = searching.await;
            let _ = this.update(cx, |this, cx| {
                this.shown = match found {
                    Ok(found) => Shown::Found(found),
                    Err(err) => Shown::Failed(format!("{err:#}")),
                };
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// A group for each file `found`: the file, then its matching lines, each
    /// opening the file.
    fn groups(&self, found: &Found, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if found.files.is_empty() {
            return vec![ui::note("Nothing found.", p.muted_foreground, p).into_any_element()];
        }
        let machine = self.machine.read(cx).profile().id.clone();
        let dir = self.project.dir.to_string_lossy().into_owned();
        let mut groups = Vec::new();
        for (file_ix, file) in found.files.iter().enumerate() {
            let mut rows = Vec::new();
            let ask = Ask::File { machine: machine.clone(), project: Some(self.project.clone()), path: file.path.clone() };
            let name = relative(&dir, &file.path);
            let opens = ask.clone();
            rows.push(ui::row(
                SharedString::from(format!("found-{file_ix}")),
                IconName::File,
                name,
                (file.matches.len().to_string(), p.muted_foreground),
                p,
                cx.listener(move |_, _, _, cx| cx.emit(opens.clone())),
            ));
            for (ix, found) in file.matches.iter().enumerate() {
                let opens = ask.clone();
                rows.push(ui::row(
                    SharedString::from(format!("found-{file_ix}-{ix}")),
                    IconName::Search,
                    found.text.trim().to_owned(),
                    (found.line.to_string(), p.muted_foreground),
                    p,
                    cx.listener(move |_, _, _, cx| cx.emit(opens.clone())),
                ));
            }
            groups.push(ui::group(rows, p).into_any_element());
        }
        if found.truncated {
            groups.push(ui::note(format!("The first {} of {} matches.", tools::SEARCH_MATCHES, found.total_matches), p.muted_foreground, p).into_any_element());
        }
        groups
    }
}

/// `path` as it is under the project's folder `dir`, else whole.
fn relative(dir: &str, path: &str) -> String {
    path.strip_prefix(dir).map(|rest| rest.trim_start_matches(['/', '\\'])).unwrap_or(path).to_owned()
}

impl Render for SearchView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let shown = match &self.shown {
            Shown::Nothing => Vec::new(),
            Shown::Searching => vec![ui::note("Searching…", p.muted_foreground, &p).into_any_element()],
            Shown::Found(found) => self.groups(found, &p, cx),
            Shown::Failed(why) => vec![ui::note(why.clone(), p.danger, &p).into_any_element()],
        };
        let search = ui::action("search-go", "Search", true, &p).icon(IconName::Search).on_click(cx.listener(|this, _, _, cx| this.search(cx)));
        let query = h_flex().px(p.gutter).pb_2().gap_2().items_center().child(div().flex_1().min_w_0().child(Input::new(&self.query))).child(search);
        let header = ui::header(Some(ui::back(cx)), format!("{} · Search", self.project.name), None, &p);
        ui::screen("search", v_flex().child(header).child(query), ui::page().children(shown))
    }
}

#[cfg(test)]
mod tests {
    use super::relative;

    #[test]
    fn a_match_is_named_from_its_project() {
        assert_eq!(relative("/home/me/api", "/home/me/api/src/session.rs"), "src/session.rs");
        assert_eq!(relative("C:\\work\\api", "C:\\work\\api\\src\\session.rs"), "src\\session.rs");
        assert_eq!(relative("/home/me/api", "/etc/hosts"), "/etc/hosts");
    }
}
