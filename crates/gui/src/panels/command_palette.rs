//! The command palette (Ctrl+Shift+P): the app's commands by name, each with its
//! key, like VS Code's. Choosing one does what its key does.
//!
//! The commands are the workspace's actions, and the entries plugins add (which
//! have no key); the palette only lists them. Typing keeps the commands whose
//! title contains the query (the palette's own filter).

use std::rc::Rc;

use gpui_kit::component::command::CommandItem;
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::*;

use crate::ui::palette::{PaletteDelegate, PaletteRow};

/// A command as the palette lists it.
struct Listed {
    title: SharedString,
    choice: CommandChoice,
    /// The key that runs it, where it has one.
    key: Option<Kbd>,
}

/// The command chosen.
#[derive(Clone)]
pub enum CommandChoice {
    Action(Rc<dyn Action>),
    /// The entry at this index of those passed besides the actions.
    Other(usize),
}

/// The contents of the command palette; choosing a row yields its command.
pub struct CommandPalette {
    commands: Vec<Listed>,
}

impl CommandPalette {
    /// List `actions`, titles with their actions, then the `others`. The keys are
    /// looked up from where the keyboard is now, so open the palette after this.
    pub fn new(actions: Vec<(&'static str, Box<dyn Action>)>, others: Vec<SharedString>, window: &Window) -> Self {
        let actions = actions.into_iter().map(|(title, action)| {
            let key = Kbd::binding_for_action(action.as_ref(), None, window);
            Listed { title: title.into(), choice: CommandChoice::Action(Rc::from(action)), key }
        });
        let others = others.into_iter().enumerate().map(|(ix, title)| Listed { title, choice: CommandChoice::Other(ix), key: None });
        Self { commands: actions.chain(others).collect() }
    }
}

impl PaletteDelegate for CommandPalette {
    type Choice = CommandChoice;

    const ID: &'static str = "command-palette";
    const WIDTH: Pixels = px(640.);
    const MAX_HEIGHT: Pixels = px(420.);
    const LARGE: bool = true;
    const SHRINKS_WITH_WINDOW: bool = true;

    fn placeholder(&self) -> SharedString {
        "Type the name of a command".into()
    }

    fn rows(&self, _: &str, cx: &App) -> Vec<PaletteRow<CommandChoice>> {
        let foreground = cx.theme().foreground;
        self.commands
            .iter()
            .map(|command| {
                let (title, key) = (command.title.clone(), command.key.clone());
                let item = CommandItem::new().label(title.clone()).child(move |_, _| {
                    h_flex().w_full().gap_2().justify_between().child(div().text_color(foreground).child(title.clone())).children(key.clone())
                });
                PaletteRow { item, choice: command.choice.clone() }
            })
            .collect()
    }

    fn empty_text(&self) -> &'static str {
        "No matching commands"
    }
}
