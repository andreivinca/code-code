//! The phone's screens in a phone-sized window, on a scripted machine:
//! `cargo run -p code-code-mobile --features preview --bin code-code-mobile-preview`. The
//! machine is added already and doesn't know the phone yet: its first
//! connection asks for the account's password, [`PASSWORD`].

use std::sync::Arc;
use std::time::Duration;

use code_code_mobile::assets::Assets;
use code_code_mobile::chats::Chats;
use code_code_mobile::fonts;
use code_code_mobile::phone::{self, Phone, Setup};
use code_code_mobile::profiles::{Profile, Profiles, new_id};
use code_code_mobile::scripted::machine::ScriptedMachine;
use gpui_kit::{AppContext as _, Bounds, TaskExt as _, WindowBounds, WindowOptions, px, size};
use tracing_subscriber::EnvFilter;

/// The time between the scripted agent's steps: slow enough to watch.
const PACE: Duration = Duration::from_millis(600);

/// The scripted account's password.
const PASSWORD: &str = "scripted";

/// A phone's screen, in points.
const SCREEN: (f32, f32) = (390., 844.);

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().with_env_filter(EnvFilter::from_default_env()).init();
    let runtime = tokio::runtime::Runtime::new()?;
    let home = tempfile::tempdir()?;
    let machine = runtime.block_on(ScriptedMachine::start(&home.path().join("machine"), PACE))?;
    machine.ask_password(PASSWORD);
    let mut profiles = Profiles::load(&home.path().join("phone"))?;
    profiles.put(Profile { id: new_id(), name: "Scripted".into(), host: "scripted.lan".into(), port: 22, user: "me".into(), fingerprint: None })?;
    let chats = Chats::load(&home.path().join("phone"))?;
    let setup = Setup { profiles, chats, dial: Arc::new(machine) };
    let handle = runtime.handle().clone();
    gpui_kit::application().with_assets(Assets).run(move |cx| {
        fonts::add(cx);
        gpui_kit::init(cx);
        phone::init(handle, cx);
        let bounds = Bounds::centered(None, size(px(SCREEN.0), px(SCREEN.1)), cx);
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..WindowOptions::default() };
        gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| Phone::new(setup, window, cx))).detach_and_log_err(cx);
    });
    Ok(())
}
