//! Project-wide text search in Explorer. File and line matches open the file
//! in the same workspace as the folder being browsed.

use std::time::Duration;

use code_code_core::paths;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable as _, h_flex};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement, ParentElement as _, SharedString, Styled as _, Subscription, Task, TextInputAction, Window, div};

use super::ExplorerView;
use crate::phone::colors::Palette;
use crate::phone::{Ask, ui};
use crate::tools::{self, Found};

/// Replacing the state drops the timer or request for the previous input.
pub(super) enum Search {
    Idle,
    Waiting { _delay: Task<()> },
    Searching { _request: Task<()> },
    Found(Found),
    Failed(String),
}

impl ExplorerView {
    pub(super) fn search_input(window: &mut Window, cx: &mut Context<Self>) -> (Entity<InputState>, Subscription) {
        let query = cx.new(|cx| InputState::new(window, cx).input_action(TextInputAction::Search).placeholder("Search in project files"));
        let events = cx.subscribe(&query, |this, _, event: &InputEvent, cx| match event {
            InputEvent::Change => this.query_changed(cx),
            InputEvent::PressEnter { .. } => this.search(cx),
            _ => {}
        });
        (query, events)
    }

    /// Wait for a pause in typing before asking the remote machine to search.
    fn query_changed(&mut self, cx: &mut Context<Self>) {
        // Enter can also emit Change with the same value. Keep the request
        // just submitted by the keyboard running in that case.
        let value = self.query.read(cx).value();
        let term = value.trim();
        if term == self.term {
            return;
        }
        term.clone_into(&mut self.term);
        self.search = if term.is_empty() {
            Search::Idle
        } else {
            let delay = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(300)).await;
                let _ = this.update(cx, |this, cx| this.search(cx));
            });
            Search::Waiting { _delay: delay }
        };
        cx.notify();
    }

    pub(super) fn search(&mut self, cx: &mut Context<Self>) {
        if self.term.is_empty() || matches!(self.search, Search::Searching { .. }) {
            return;
        }
        let query = self.term.clone();
        let target = self.target.clone();
        let searching = self.machine.read(cx).with_session(move |session| tools::search_files(session, target, query));
        let request = cx.spawn(async move |this, cx| {
            let found = searching.await;
            let _ = this.update(cx, |this, cx| {
                this.search = match found {
                    Ok(found) => Search::Found(found),
                    Err(err) => Search::Failed(format!("{err:#}")),
                };
                cx.notify();
            });
        });
        self.search = Search::Searching { _request: request };
        cx.notify();
    }

    pub(super) fn search_bar(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let search = ui::header_button("search-go", IconName::Search, "Search", p).on_click(cx.listener(|this, _, _, cx| this.search(cx)));
        let input = Input::new(&self.query).large().cleanable(true);
        h_flex().px(p.gutter).pb_2().gap_2().items_center().child(div().flex_1().min_w_0().child(input)).child(search)
    }

    /// A group for each file `found`: the file, then its matching lines, each
    /// opening the file.
    pub(super) fn groups(&self, found: &Found, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if found.files.is_empty() {
            return vec![ui::note("Nothing found.", p.muted_foreground, p).into_any_element()];
        }
        let machine = self.machine.read(cx).profile().id.clone();
        let dir = self.target.dir();
        let mut groups = Vec::new();
        for (file_ix, file) in found.files.iter().enumerate() {
            let mut rows = Vec::new();
            let ask = Ask::File { machine: machine.clone(), target: Some(self.target.clone()), path: file.path.clone() };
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
    paths::spelled_below(path, dir).unwrap_or(path).to_owned()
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
