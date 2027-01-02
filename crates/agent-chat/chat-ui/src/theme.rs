// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf: crates/loft-ui/src/theme.rs, and changed: the program the chat is in may give it a background of its own, and its ghost buttons fill plainer with the accent while hovered, their text the foreground over it (`Palette::ghost`).
//! Read the embedding application's theme once per render.

use agent_chat_model::active::LeadOf;
use gpui_kit::component::button::ButtonCustomVariant;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Hsla, Pixels, SharedString, px, rgb};

/// How much of the accent fills a [`ghost`] button while hovered, and while pressed.
pub(crate) const GHOST_HOVER_OPACITY: f32 = 0.3;
const GHOST_ACTIVE_OPACITY: f32 = 0.4;

/// On a desktop, whose header has no card to fill the switch with: the switch's
/// fill, the foreground laid over the header as the phone's card is laid over
/// its page (Sabra2's `floatingSurface`, at 0x17 alpha), and the same again
/// while pressed.
const DESKTOP_FILL_OPACITY: f32 = 0x17 as f32 / 255.;
const DESKTOP_PRESSED_OPACITY: f32 = 2. * DESKTOP_FILL_OPACITY;

/// The gold of a Lead's threads, darker on a light theme so its text can be read.
const LEAD_ON_DARK: u32 = 0xD1B464;
const LEAD_ON_LIGHT: u32 = 0x8F6400;

/// The green of the threads of a test machine's Lead, in place of that gold.
const TEST_LEAD_ON_DARK: u32 = 0x5FB56A;
const TEST_LEAD_ON_LIGHT: u32 = 0x2E7D3A;

/// How much of its color a Lead's chat has over its page, over the surfaces lifted from
/// the page, and over its lines.
const LEAD_PAGE_OPACITY: f32 = 0.05;
const LEAD_SURFACE_OPACITY: f32 = 0.12;
const LEAD_BORDER_OPACITY: f32 = 0.22;

/// The look of a borderless button that only shows a fill while hovered: the accent,
/// plainer than the faint one of the toolkit's ghost buttons.
fn ghost(cx: &App) -> ButtonCustomVariant {
    let theme = cx.theme();
    ButtonCustomVariant::new(cx)
        .foreground(theme.secondary_foreground)
        .hover(theme.primary.opacity(GHOST_HOVER_OPACITY))
        .hover_foreground(theme.foreground)
        .active(theme.primary.opacity(GHOST_ACTIVE_OPACITY))
}

/// Colors and metrics a view needs for one frame. Built once per render.
#[derive(Clone)]
pub struct Palette {
    pub dark: bool,
    pub background: Hsla,
    /// What the header sits on, and on a phone the list of threads: the page
    /// of the program the chat is in. Apart from the background only where
    /// that program shows the chat as a card lifted from its page.
    pub page: Hsla,
    pub foreground: Hsla,
    pub muted_foreground: Hsla,
    pub faint_foreground: Hsla,
    pub sidebar: Hsla,
    pub elevated: Hsla,
    pub border: Hsla,
    pub muted: Hsla,
    pub hover: Hsla,
    pub selected: Hsla,
    pub bubble: Hsla,
    pub accent: Hsla,
    pub accent_foreground: Hsla,
    pub accent_soft: Hsla,
    /// The look of the borderless buttons, which show a fill only while hovered.
    pub ghost: ButtonCustomVariant,
    pub info: Hsla,
    /// The checks of a message the agent took.
    pub taken: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
    pub warning_soft: Hsla,
    pub danger: Hsla,
    pub danger_soft: Hsla,
    /// The gold that tells a Lead's threads from the projects'.
    pub lead: Hsla,
    /// The green that tells those of a test machine's Lead.
    pub test_lead: Hsla,
    pub mono: SharedString,
    pub mono_size: Pixels,
    pub content_width: Pixels,
    /// Vertical rhythm between timeline rows.
    pub row_gap: Pixels,
    /// Laid out for a phone ([`crate::layout::Layout::Phone`]): room for
    /// fingers, and what a desktop shows on hover always shown.
    pub phone: bool,
    /// The room between the conversation and the screen's sides.
    pub gutter: Pixels,
    /// The size of a round button, for a pointer or for a finger.
    pub touch: Pixels,
    /// The side of the composer's round buttons, and the height of its model
    /// pill on a phone: as Claude's app has them.
    pub composer_button: Pixels,
    /// The height of the top rows, a thread's header and the list's search
    /// row: on a desktop, as the panels of the program the chat is in have
    /// their headers.
    pub header_height: Pixels,
}

/// The chat's background in another program's window, when that program
/// gives one (a shade apart from its own panels); else the theme's.
pub struct EmbeddedBackground(pub Hsla);

impl gpui_kit::Global for EmbeddedBackground {}

/// The chat shown as a card lifted from the page of the program it is in, as
/// a phone shows it: the card is the chat's background, what the chat lifts
/// from it (its cards, chips, popups, the user's messages and its buttons'
/// fills) is `lifted`, and the header stays on the page.
pub struct CardChat {
    pub card: Hsla,
    pub lifted: Hsla,
}

impl gpui_kit::Global for CardChat {}

impl Palette {
    pub fn of(cx: &App) -> Self {
        let theme = cx.theme();
        let c = &theme.colors;
        let phone = crate::layout::Layout::of(cx).is_phone();
        let background = cx
            .try_global::<EmbeddedBackground>()
            .map_or(c.background, |embedded| embedded.0);
        let card = cx.try_global::<CardChat>();
        Self {
            dark: theme.mode.is_dark(),
            background: card.map_or(background, |card| card.card),
            page: background,
            foreground: c.foreground,
            muted_foreground: c.muted_foreground,
            faint_foreground: c.muted_foreground.opacity(0.7),
            sidebar: c.sidebar,
            elevated: card.map_or(c.popover, |card| card.lifted),
            border: c.border,
            muted: card.map_or(c.muted, |card| card.lifted),
            hover: c.list_hover,
            selected: c.list_active,
            bubble: card.map_or(c.secondary, |card| card.lifted),
            accent: c.primary,
            accent_foreground: c.primary_foreground,
            accent_soft: c.primary.opacity(0.14),
            ghost: ghost(cx),
            info: c.info,
            taken: c.blue,
            success: c.success,
            warning: c.warning,
            warning_soft: c.warning.opacity(0.10),
            danger: c.danger,
            danger_soft: c.danger.opacity(0.10),
            lead: match theme.mode.is_dark() {
                true => rgb(LEAD_ON_DARK).into(),
                false => rgb(LEAD_ON_LIGHT).into(),
            },
            test_lead: match theme.mode.is_dark() {
                true => rgb(TEST_LEAD_ON_DARK).into(),
                false => rgb(TEST_LEAD_ON_LIGHT).into(),
            },
            mono: theme.mono_font_family.clone(),
            mono_size: theme.mono_font_size,
            content_width: px(780.),
            row_gap: px(12.),
            phone,
            gutter: if phone { px(16.) } else { px(24.) },
            touch: if phone { code_code_touch_kit::TOUCH_TARGET } else { px(30.) },
            composer_button: if phone { px(36.) } else { px(30.) },
            header_height: if phone { px(60.) } else { px(36.) },
        }
    }

    /// The fill of the buttons in a desktop's title bar: the thread switch, and those of
    /// the program the chat is in that stand beside it.
    pub fn bar_fill(&self) -> Hsla {
        self.foreground.opacity(DESKTOP_FILL_OPACITY)
    }

    /// The fill of such a button while it is hovered or pressed.
    pub fn bar_fill_pressed(&self) -> Hsla {
        self.foreground.opacity(DESKTOP_PRESSED_OPACITY)
    }

    /// The color of the Lead `of` such a machine.
    pub fn lead_color(&self, of: LeadOf) -> Hsla {
        match of {
            LeadOf::Machine => self.lead,
            LeadOf::TestMachine => self.test_lead,
        }
    }

    /// The palette with a touch of the Lead's color, for the chat of the Lead `of` such a
    /// machine.
    pub fn tinted(self, of: LeadOf) -> Self {
        let lead = self.lead_color(of);
        let surface = |color: Hsla| color.blend(lead.opacity(LEAD_SURFACE_OPACITY));
        Self {
            background: surface(self.background),
            page: self.page.blend(lead.opacity(LEAD_PAGE_OPACITY)),
            elevated: surface(self.elevated),
            muted: surface(self.muted),
            hover: surface(self.hover),
            selected: surface(self.selected),
            bubble: surface(self.bubble),
            border: self.border.blend(lead.opacity(LEAD_BORDER_OPACITY)),
            accent: lead,
            accent_soft: lead.opacity(0.14),
            ..self
        }
    }
}

/// "now", "5m", "3h", "2d", "4w".
pub fn relative_time(ms: i64) -> String {
    let now = web_time::SystemTime::now()
        .duration_since(web_time::SystemTime::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(ms);
    let secs = (now.saturating_sub(ms) / 1000).max(0);
    match secs {
        0..=59 => "now".into(),
        60..=3599 => format!("{}m", secs / 60),
        3600..=86_399 => format!("{}h", secs / 3600),
        86_400..=604_799 => format!("{}d", secs / 86_400),
        _ => format!("{}w", secs / 604_800),
    }
}
