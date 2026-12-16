//! code-code on Android: the native library the activity loads. Its
//! [`android_main`] starts the phone's app (`code-code-mobile`) on GPUI's
//! Android platform (`gpui-mobile`), its machines and key kept in the app's
//! private storage.

#[cfg(target_os = "android")]
mod android {
    use std::panic::AssertUnwindSafe;

    use std::rc::Rc;

    use code_code_mobile::app::SoftKeyboard;
    use code_code_mobile::keyboard::Field;
    use code_code_mobile::secrets::FileSecrets;
    use gpui_mobile::TextField;
    use gpui_mobile::android::jni;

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
        let (pasted, keyboard) = futures::channel::mpsc::unbounded();
        platform.0.on_keyboard_content(move |item| {
            if pasted.unbounded_send(item).is_err() {
                log::info!("the keyboard pasted after the app stopped taking it");
            }
        });
        let field = Rc::new(|field| gpui_mobile::set_text_field(text_field(field)));
        let soft_keyboard = SoftKeyboard { content: Some(keyboard), field: Some(field) };
        code_code_mobile::app::run(gpui_kit::Application::with_platform(platform.into_rc()), &dir, &secrets, soft_keyboard)
    }

    /// The keyboard's kind of field for what the app's `field` is for.
    fn text_field(field: Field) -> TextField {
        match field {
            Field::Lines => TextField::MultiLine,
            Field::Line => TextField::SingleLine,
            Field::Search => TextField::Search,
            Field::Password => TextField::Password,
        }
    }
}
