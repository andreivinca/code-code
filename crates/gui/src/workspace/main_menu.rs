//! The main menu, at the start of the title bar: File, View, Build and Debug.

use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{IconName, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use code_code_core::plugin::remote::Opening;
use code_code_touch_kit::RoomyDropdownMenu as _;

use super::actions::*;
use super::{WorkspaceEvent, WorkspaceView};
use crate::network;
use crate::shell::RemoteCommand;
use crate::theme;
use crate::ui::buttons;
use crate::updates;

/// What the main menu says of a workspace, and the view its commands act on.
struct MainMenu {
    view: WeakEntity<WorkspaceView>,
    /// What the project is called (Close Solution).
    noun: SharedString,
    explorer_title: SharedString,
    has_terminals: bool,
    mcp_url: String,
    open_commands: Rc<[Opening]>,
    remote_commands: Rc<[RemoteCommand]>,
}

impl WorkspaceView {
    /// The main menu, the app's name and the network's button.
    pub(super) fn render_main_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let workspace = self.model.read();
        let menu = Rc::new(MainMenu {
            view: cx.weak_entity(),
            noun: workspace.project_info().map_or_else(|| "Project".into(), |project| project.noun.clone().into()),
            explorer_title: self.explorer_title().into(),
            has_terminals: workspace.has_terminals(),
            mcp_url: code_code_mcp::local_url(self.mcp_port()),
            open_commands: self.open_commands.clone(),
            remote_commands: self.remote_commands.clone(),
        });
        let button = buttons::ghost_button(Button::new("main-menu"), cx).icon(IconName::Menu).small().tooltip("Menu").roomy_dropdown_menu(move |popup, window, cx| {
            let (file, view, build) = (menu.clone(), menu.clone(), menu.clone());
            popup
                .submenu("File", window, cx, move |popup, _, _| file.file(popup))
                .submenu("View", window, cx, move |popup, _, _| view.view(popup))
                .submenu("Build", window, cx, move |popup, _, _| build.build(popup))
                .submenu("Debug", window, cx, |popup, _, _| debug_menu(popup))
                .separator()
                .item(PopupMenuItem::new("Check for Updates").on_click(|_, _, cx| updates::check_now(cx)))
        });
        h_flex()
            .h_full()
            .items_center()
            .gap_1()
            .child(div().occlude().child(button))
            .child(div().px_1().font_weight(FontWeight::NORMAL).text_color(rgb(theme::BRIGHT)).child("code-code"))
            .child(div().occlude().child(network::button(&self.ide)))
            .into_any_element()
    }
}

impl MainMenu {
    fn file(&self, menu: PopupMenu) -> PopupMenu {
        let menu = self.open_commands.iter().enumerate().fold(menu, |menu, (ix, opening)| self.open_item(menu, ix, opening));
        let menu = self.remote_commands.iter().fold(menu, |menu, remote| {
            let (view, kind) = (self.view.clone(), remote.kind);
            menu.item(PopupMenuItem::new(remote.label).on_click(move |_, _, cx| {
                let _ = view.update(cx, |_, cx| cx.emit(WorkspaceEvent::StartRemoteFlow(kind)));
            }))
        });
        let mcp_url = self.mcp_url.clone();
        menu.menu("Open File...", Box::new(OpenFile))
            .menu("Go to File...", Box::new(GoToFile))
            .menu("Find in Files...", Box::new(FindInFiles))
            .menu("Next Search Result", Box::new(NextSearchResult))
            .menu("Previous Search Result", Box::new(PreviousSearchResult))
            .separator()
            .menu("Save", Box::new(Save))
            .menu("Save All", Box::new(SaveAll))
            .separator()
            .menu(format!("Close {}", self.noun), Box::new(CloseProject))
            .separator()
            .item(PopupMenuItem::new("Copy MCP Server URL").on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(mcp_url.clone()));
            }))
            .menu("Open Agent Instructions", Box::new(OpenAgentInstructions))
            .menu("Open Project Memory", Box::new(OpenProjectMemory))
            .menu("Phone Notifications", Box::new(OpenPhoneNotifications))
    }

    /// The entry of a plugin's open command, the one at `ix`. The first one has the key
    /// (Ctrl+Shift+O); the menu shows it.
    fn open_item(&self, menu: PopupMenu, ix: usize, opening: &Opening) -> PopupMenu {
        let label = opening.label().to_string();
        if ix == 0 {
            return menu.menu(label, Box::new(OpenProjectFile));
        }
        let (view, opening) = (self.view.clone(), opening.clone());
        menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
            let _ = view.update(cx, |this, cx| this.prompt_open_project_file(&opening, window, cx));
        }))
    }

    fn view(&self, menu: PopupMenu) -> PopupMenu {
        menu.when(self.has_terminals, |menu| menu.menu("Terminal", Box::new(ToggleTerminal)).menu("New Terminal", Box::new(NewTerminal)))
            .menu("Lead", Box::new(ToggleLead))
            .menu("Projects", Box::new(ToggleProjects))
            .menu("Chat", Box::new(ToggleChat))
            .menu("Right Panel", Box::new(ToggleRightPanel))
            .menu("Editor Area", Box::new(ToggleEditorArea))
            .menu("Sync with Active Document", Box::new(RevealInExplorer))
            .separator()
            .menu(self.explorer_title.clone(), Box::new(ShowExplorer))
            .menu("Search", Box::new(FindInFiles))
            .menu("Changes", Box::new(ShowChanges))
    }

    fn build(&self, menu: PopupMenu) -> PopupMenu {
        menu.menu(format!("Build {}", self.noun), Box::new(BuildAll))
            .menu(format!("Rebuild {}", self.noun), Box::new(RebuildAll))
            .menu("Build Startup Projects", Box::new(BuildStartup))
    }
}

fn debug_menu(menu: PopupMenu) -> PopupMenu {
    menu.menu("Start / Continue", Box::new(Start))
        .menu("Start Without Debugging", Box::new(StartWithoutDebugging))
        .menu("Stop", Box::new(Stop))
        .menu("Restart", Box::new(Restart))
        .separator()
        .menu("Break All", Box::new(BreakAll))
        .menu("Step Over", Box::new(StepOver))
        .menu("Step Into", Box::new(StepInto))
        .menu("Step Out", Box::new(StepOut))
        .separator()
        .menu("Toggle Breakpoint", Box::new(ToggleBreakpoint))
}
