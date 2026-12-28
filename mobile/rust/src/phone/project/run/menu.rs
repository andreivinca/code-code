//! The run menu, as the desktop's run toolbar has it: the project plugin's
//! sections (startup, launch profile, configuration, Make's targets), each with
//! the choice made checked. Long ones are searched.

use code_code_touch_kit::{SheetHeader, bottom_sheet, close_bottom_sheet, sheet_body, sheet_group, sheet_heading, sheet_sections_height};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, SharedString,
    Subscription, TestSupportExt as _, TextInputAction, Window, div, px,
};

use crate::phone::colors::Palette;
use crate::phone::ui;
use crate::tools::{Run, RunChoice, RunOption};

/// The most choices of a section that a menu offers without a search.
const UNSEARCHED: usize = 8;

/// The room the search takes over the sections.
const SEARCH_HEIGHT: Pixels = px(54.);

/// What is told of a choice: its section, and its id.
type Pick = Box<dyn Fn(String, String, &mut Window, &mut App)>;

/// Offer the choices of `run`; `pick` hears the one made, once the menu is closed.
pub(super) fn open(run: &Run, pick: impl Fn(String, String, &mut Window, &mut App) + 'static, window: &mut Window, cx: &mut App) {
    let options = run.options.clone();
    let searched = options.iter().any(|option| option.choices.len() > UNSEARCHED);
    let height = sheet_sections_height(options.iter().map(|option| option.choices.len()))
        + if searched {
            SEARCH_HEIGHT
        } else {
            px(0.)
        };
    let (starts, how) = (run.starts.clone(), run.how.clone());
    let menu = cx.new(|cx| Menu { options, search: searched.then(|| Search::new(window, cx)), pick: Box::new(pick) });
    bottom_sheet(window, cx, |_| {}, move |_, _| {
        let header = SheetHeader::new(starts.clone(), IconName::Frame);
        let header = match how.is_empty() {
            true => header,
            false => header.subtitle(None, how.clone()),
        };
        (header, height, menu.clone())
    });
}

/// The menu, while it is open.
struct Menu {
    options: Vec<RunOption>,
    /// The search over the sections; `None` when they are all short.
    search: Option<Search>,
    pick: Pick,
}

/// What the user types to find a choice.
struct Search {
    input: Entity<InputState>,
    _typed: Subscription,
}

impl Search {
    fn new(window: &mut Window, cx: &mut Context<Menu>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).input_action(TextInputAction::Search).placeholder("Search…"));
        let typed = cx.subscribe(&input, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self { input, _typed: typed }
    }
}

impl Menu {
    /// The choices of the section `title` that are `found`, under its title.
    fn section(&self, title: &str, found: &[&RunChoice], p: &Palette, cx: &mut Context<Self>) -> [AnyElement; 2] {
        let rows: Vec<AnyElement> = found
            .iter()
            .map(|choice| {
                let (section, id) = (title.to_owned(), choice.id.clone());
                let pick = cx.listener(move |this, _, window, cx| {
                    close_bottom_sheet(window, cx);
                    (this.pick)(section.clone(), id.clone(), window, cx);
                });
                ui::choice(SharedString::from(format!("run-{title}-{}", choice.id)), choice.label.clone(), choice.selected, p, pick)
            })
            .collect();
        [sheet_heading(title.to_owned(), None, cx).into_any_element(), sheet_group(rows, cx).into_any_element()]
    }
}

impl Render for Menu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let query = self.search.as_ref().map(|search| search.input.read(cx).value().trim().to_lowercase()).unwrap_or_default();
        let mut sections = Vec::new();
        for option in &self.options {
            let found: Vec<&RunChoice> = option.choices.iter().filter(|choice| choice.label.to_lowercase().contains(&query)).collect();
            if !found.is_empty() {
                sections.extend(self.section(&option.section, &found, &p, cx));
            }
        }
        let search = self.search.as_ref().map(|search| {
            let input = Input::new(&search.input).large().cleanable(true).prefix(Icon::new(IconName::Search).with_size(px(18.)));
            div().id("run-search").test_support().child(input)
        });
        let nothing = sections.is_empty().then(|| ui::note("Nothing matches", p.muted_foreground, &p));
        sheet_body().children(search).children(nothing).children(sections)
    }
}
