//! The button that runs the tests, and the list joined to it: the commands that can test the
//! project, which the user chooses among, adds to, changes and removes.

use code_code_core::state::TestCommandChange;
use code_code_view_ui::test_runs::run_label;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::base::{Popover, PopoverState};
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Escape, Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{TestsEvent, TestsPanel};
use crate::theme;
use crate::ui::{buttons, popup};

/// The width of the list, in a window that has room for it.
const WIDTH: Pixels = px(440.);

/// The height of a row of the list, which the input in its place has too.
const ROW_HEIGHT: Pixels = px(30.);

/// What the list leaves of the window at its sides.
const WINDOW_MARGIN: Pixels = px(16.);

impl TestsPanel {
    /// The button that runs all the tests of the command chosen, joined to the one that opens
    /// the list of commands.
    pub(super) fn render_run(&self, cx: &mut Context<Self>) -> Div {
        let run = buttons::accent_button(Button::new("run-tests"), cx)
            .small()
            .rounded_r(px(0.))
            .icon(AssetIcon::FlaskConical)
            .label(run_label(self.list.known()))
            .when_some(self.list.known().command().map(str::to_string), Button::tooltip)
            .on_click(cx.listener(|this, _, _, cx| this.run_all(cx)));
        h_flex().flex_none().gap_px().child(run).child(self.render_commands(cx))
    }

    /// What opens the list of commands.
    fn render_commands(&self, cx: &mut Context<Self>) -> Popover {
        let panel = cx.entity();
        Popover::new("tests-commands-popover")
            .anchor(Anchor::TopRight)
            .offset(px(6.))
            .trigger_with(|_, _, cx| {
                buttons::accent_button(Button::new("tests-commands"), cx)
                    .small()
                    .rounded_l(px(0.))
                    .w(px(22.))
                    .px_0()
                    .icon(AssetIcon::ChevronDown)
                    .tooltip("Choose the Command")
                    .into_any_element()
            })
            .content(move |_, window, cx| {
                let popover = cx.entity();
                window.use_keyed_state(("tests-commands-list", popover.entity_id()), cx, |_, cx| CommandList::new(panel, popover, cx))
            })
    }
}

/// The list of commands, which lives while it is open. It is drawn with the panel, so it shows
/// what changes there.
struct CommandList {
    panel: Entity<TestsPanel>,
    popover: Entity<PopoverState>,
    /// The row that is an input.
    typing: Option<Typing>,
    focus: FocusHandle,
}

/// A command being typed.
struct Typing {
    /// The added command it takes the place of; `None` for a new one.
    replaces: Option<String>,
    input: Entity<InputState>,
    _events: Subscription,
}

impl CommandList {
    fn new(panel: Entity<TestsPanel>, popover: Entity<PopoverState>, cx: &mut Context<Self>) -> Self {
        Self { panel, popover, typing: None, focus: cx.focus_handle() }
    }

    /// Turn the row of the added command `replaces` into an input, or that of a new one for `None`.
    fn type_in(&mut self, replaces: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let command = replaces.clone().unwrap_or_default();
        let end = command.len();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("The command that runs the tests").default_value(command));
        input.update(cx, |input, cx| {
            input.set_selected_range(end..end, cx);
            input.focus(window, cx);
        });
        let events = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.take_typed(window, cx);
            }
        });
        self.typing = Some(Typing { replaces, input, _events: events });
        cx.notify();
    }

    /// Run the tests with the command typed from now on; none typed changes nothing.
    fn take_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(typing) = self.stop_typing(window, cx) else {
            return;
        };
        let command = typing.input.read(cx).value().trim().to_string();
        if !command.is_empty() {
            self.change(TestCommandChange::Choose { command, replaces: typing.replaces }, cx);
        }
    }

    /// Turn the input back into its row; what was typed, if anything was.
    fn stop_typing(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Typing> {
        let typing = self.typing.take()?;
        self.focus.focus(window, cx);
        cx.notify();
        Some(typing)
    }

    fn change(&self, change: TestCommandChange, cx: &mut Context<Self>) {
        self.panel.update(cx, |_, cx| cx.emit(TestsEvent::ChangeCommands(change)));
    }

    /// The command numbered `ix` of the list: one of the project's kind, or one the user added,
    /// which can be changed and removed.
    fn render_command(&self, ix: usize, command: &str, is_added: bool, is_chosen: bool, cx: &mut Context<Self>) -> AnyElement {
        let accent: Hsla = rgb(theme::CHOSEN).into();
        let (muted, hover) = (cx.theme().muted_foreground, cx.theme().secondary_hover);
        let (shown, chosen) = (SharedString::from(command.to_string()), command.to_string());
        let row = h_flex()
            .id(("tests-command", ix))
            .test_support()
            .role(Role::ListBoxOption)
            .aria_label(shown.clone())
            .aria_selected(is_chosen)
            .h(ROW_HEIGHT)
            .px_2()
            .gap_2()
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|row| row.bg(hover))
            .child(div().flex_none().size_4().when(is_chosen, |mark| mark.child(Icon::new(AssetIcon::Check).small().text_color(accent))))
            .child(div().flex_1().min_w_0().truncate().font_family(cx.theme().mono_font_family.clone()).text_xs().child(shown.clone()))
            .tooltip(move |window, cx| Tooltip::new(shown.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.change(TestCommandChange::Choose { command: chosen.clone(), replaces: None }, cx);
                this.popover.update(cx, |popover, cx| popover.dismiss(window, cx));
            }));
        if !is_added {
            return row.child(div().flex_none().text_xs().text_color(muted).child("Default")).into_any_element();
        }
        let (edited, removed) = (command.to_string(), command.to_string());
        let edit = buttons::icon_button(("edit-tests-command", ix), AssetIcon::Pencil, "Edit", cx).on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.type_in(Some(edited.clone()), window, cx);
        }));
        let remove = buttons::icon_button(("remove-tests-command", ix), AssetIcon::Trash, "Delete", cx).on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.change(TestCommandChange::Remove(removed.clone()), cx);
        }));
        row.child(h_flex().flex_none().child(edit).child(remove)).into_any_element()
    }

    /// The input in place of a row.
    fn render_typing(&self, typing: &Typing, cx: &App) -> AnyElement {
        let input = Input::new(&typing.input).small();
        h_flex().h(ROW_HEIGHT).child(div().flex_1().min_w_0().font_family(cx.theme().mono_font_family.clone()).child(input)).into_any_element()
    }

    /// The row that adds a command.
    fn render_add(&self, cx: &mut Context<Self>) -> AnyElement {
        let hover = cx.theme().secondary_hover;
        h_flex()
            .id("add-tests-command")
            .test_support()
            .role(Role::Button)
            .aria_label("Add Config")
            .h(ROW_HEIGHT)
            .px_2()
            .gap_2()
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|row| row.bg(hover))
            .child(Icon::new(AssetIcon::Plus).small().flex_none())
            .child("Add Config")
            .on_click(cx.listener(|this, _, window, cx| this.type_in(None, window, cx)))
            .into_any_element()
    }
}

impl Render for CommandList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (known, added, chosen) = {
            let tests = self.panel.read(cx).list.known();
            (tests.commands.clone(), tests.added.added.clone(), tests.command().map(str::to_string))
        };
        let known = known.into_iter().map(|command| (command, false));
        let mut rows = Vec::new();
        for (ix, (command, is_added)) in known.chain(added.into_iter().map(|command| (command, true))).enumerate() {
            let typing = self.typing.as_ref().filter(|typing| is_added && typing.replaces.as_ref() == Some(&command));
            rows.push(match typing {
                Some(typing) => self.render_typing(typing, cx),
                None => self.render_command(ix, &command, is_added, chosen.as_ref() == Some(&command), cx),
            });
        }
        let add = match self.typing.as_ref().filter(|typing| typing.replaces.is_none()) {
            Some(typing) => self.render_typing(typing, cx),
            None => self.render_add(cx),
        };
        let room = window.viewport_size();
        popup::frame("tests-commands-list", cx)
            .track_focus(&self.focus)
            .w(WIDTH.min(room.width - WINDOW_MARGIN))
            .p_1()
            .text_sm()
            .text_color(cx.theme().foreground)
            .child(v_flex().id("tests-commands-rows").max_h(room.height * 0.5).overflow_y_scroll().children(rows))
            .child(div().flex_none().h_px().mx_2().my_1().bg(cx.theme().border))
            .child(add)
            .on_action(cx.listener(|this, _: &Escape, window, cx| {
                this.stop_typing(window, cx);
            }))
    }
}
