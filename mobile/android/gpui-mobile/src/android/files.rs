//! Hand files the app made to Android without passing their data through Binder.

use super::jni::{self as bridge, JniExt};
use jni::objects::JValue;

/// Save `bytes`, of the type `mime`, where the user picks, as `name` unless they name it
/// otherwise. The system says how it went.
pub fn save(name: String, mime: &'static str, extension: &'static str, bytes: Vec<u8>) {
    export("save", name, mime, extension, bytes);
}

/// Keep the supplied file name and let Android resolve its MIME type.
pub fn save_original(name: String, bytes: std::sync::Arc<[u8]>) {
    export("save", name, "application/octet-stream", "", bytes);
}

/// Do `action` (`copy`, `save`, `share` or `open`) with a file of `bytes` called `name`,
/// with `extension` in place of its own.
pub(super) fn export(action: &'static str, name: String, mime: &'static str, extension: &'static str, bytes: impl AsRef<[u8]> + Send + 'static) {
    std::thread::spawn(move || {
        if let Err(error) = send(action, &name, mime, extension, bytes.as_ref()) {
            log::error!("Android export failed: {error}");
        }
    });
}

fn send(action: &str, name: &str, mime: &str, extension: &str, bytes: &[u8]) -> Result<(), String> {
    bridge::with_env(|env| {
        let activity = bridge::activity(env)?;
        let class = bridge::find_app_class(env, "dev.gpui.mobile.GpuiExport")?;
        let action = env.new_string(action).e()?;
        let name = env.new_string(name).e()?;
        let mime = env.new_string(mime).e()?;
        let extension = env.new_string(extension).e()?;
        let bytes = env.byte_array_from_slice(bytes).e()?;
        env.call_static_method(
            &class,
            jni::jni_str!("export"),
            jni::jni_sig!("(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;[B)V"),
            &[
                JValue::Object(&activity),
                JValue::Object(&action),
                JValue::Object(&name),
                JValue::Object(&mime),
                JValue::Object(&extension),
                JValue::Object(&bytes),
            ],
        ).e()?;
        Ok(())
    })
}
