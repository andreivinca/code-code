//! code-code on Android: the native library the activity loads. Its
//! `android_main` starts the phone's app (`code-code-mobile`) on GPUI's
//! Android platform (`gpui-mobile`), its machines and key kept in the app's
//! private storage.

#[cfg(target_os = "android")]
mod android {
    use std::panic::AssertUnwindSafe;
    use std::rc::Rc;

    use code_code_mobile::app::{FromPlatform, Links, MAX_PASTED_BYTES};
    use code_code_mobile::phone::CanOpen;
    use code_code_mobile::secrets::FileSecrets;
    use gpui_mobile::android::jni;
    use gpui_mobile::packages::deeplink;
    use gpui_mobile::packages::device_info::get_device_info;
    use gpui_mobile::packages::url_launcher::can_launch_url;

    /// The tag of the app's lines in logcat.
    const LOG_TAG: &str = "code-code";

    /// Called by `android-activity` on its own thread once the library is
    /// loaded. When the app ends, normally or on a panic, the process ends
    /// with it: `gpui-mobile` keeps its platform in process-wide statics set
    /// once, so a new activity in the same process would get the platform of
    /// a thread that is gone. Android starts a new process for the next launch.
    #[unsafe(no_mangle)]
    fn android_main(app: android_activity::AndroidApp) {
        android_logger::init_once(android_logger::Config::default().with_max_level(log::LevelFilter::Info).with_tag(LOG_TAG));
        jni::install_panic_hook();
        match std::panic::catch_unwind(AssertUnwindSafe(|| run(&app))) {
            Ok(Ok(())) => {
                log::info!("code-code ended");
            }
            Ok(Err(err)) => {
                log::error!("code-code stopped: {err:#}");
            }
            Err(_) => {
                log::error!("code-code stopped on the panic above");
            }
        }
        std::process::exit(0);
    }

    /// Run the app in `app`'s activity.
    fn run(app: &android_activity::AndroidApp) -> anyhow::Result<()> {
        jni::init_platform(app);
        let platform = jni::shared_platform().ok_or_else(|| anyhow::anyhow!("GPUI's Android platform didn't start"))?;
        let dir = app.internal_data_path().ok_or_else(|| anyhow::anyhow!("the app has no private storage"))?;
        // The Android Keystore isn't reached yet: the key is a file in the
        // app's private storage, which no other app can read.
        let secrets = FileSecrets::new(dir.join("secrets"));
        let (mut pasted, keyboard) = futures::channel::mpsc::channel(0);
        platform.0.on_keyboard_content(MAX_PASTED_BYTES, move |item| {
            if let Err(error) = pasted.try_send(item) {
                if error.is_full() {
                    log::info!("the keyboard pasted while what it pasted before was still being attached: dropped");
                } else {
                    log::info!("the keyboard pasted after the app stopped taking it");
                }
            }
        });
        let from_platform = FromPlatform { keyboard: Some(keyboard), links: Some(links()), can_open: Some(CanOpen(Rc::new(can_open))) };
        code_code_mobile::app::run(gpui_kit::Application::with_platform(platform.into_rc()), &dir, &secrets, &this_phone()?, from_platform)
    }

    /// Whether an app on the phone opens `link`, whose scheme the manifest says code-code
    /// asks about.
    fn can_open(link: &str) -> bool {
        can_launch_url(link).unwrap_or_else(|error| {
            log::warn!("which app opens a link couldn't be asked: {error}");
            false
        })
    }

    /// The links to code-code the user opens: the one the app started for, then those that
    /// come while it runs.
    fn links() -> Links {
        let (sender, links) = futures::channel::mpsc::unbounded();
        let opened = sender.clone();
        deeplink::set_deep_link_handler(move |link| {
            let _ = opened.unbounded_send(link.to_owned());
        });
        match deeplink::get_initial_link() {
            Ok(Some(link)) => {
                let _ = sender.unbounded_send(link);
            }
            Ok(None) => {}
            Err(error) => log::warn!("the link the app started for couldn't be read: {error}"),
        }
        links
    }

    /// This phone, for people: its maker and model (`samsung SM-S911B`).
    fn this_phone() -> anyhow::Result<String> {
        let device = get_device_info().map_err(anyhow::Error::msg)?;
        Ok(format!("{} {}", device.manufacturer, device.model))
    }
}
