//! The phone's screens in a phone-sized window, on a scripted machine:
//! `cargo run -p code-code-mobile --features preview --bin code-code-mobile-preview`. The
//! machine is added already and doesn't know the phone yet: its first
//! connection asks for the account's password, [`PASSWORD`].

use std::sync::Arc;
use std::time::Duration;

use code_code_mobile::app::{self, FromPlatform};
use code_code_mobile::assets::Assets;
use code_code_mobile::chats::Chats;
use code_code_mobile::phone::Setup;
use code_code_mobile::profiles::{Profile, Profiles, new_id};
use code_code_mobile::scripted::machine::ScriptedMachine;
use gpui_kit::{Bounds, WindowBounds, WindowOptions, px, size};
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
    let setup = Setup { profiles, chats, outbox: home.path().join("phone").join("outbox"), dial: Arc::new(machine), runtime: runtime.handle().clone() };
    gpui_kit::application().with_assets(gpui_kit_material::icons::Assets::with(Assets)).run(move |cx| {
        let bounds = Bounds::centered(None, size(px(SCREEN.0), px(SCREEN.1)), cx);
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..WindowOptions::default() };
        app::install(setup, options, FromPlatform::default(), cx);
    });
    Ok(())
}
