//! Hand encoded images to Android without exposing a workspace path or
//! passing image data through Binder.

use super::jni::{self as bridge, JniExt};
use gpui::Image;
use jni::objects::JValue;
use std::sync::Arc;

#[derive(Clone, Copy)]
pub enum ImageAction {
    Copy,
    Save,
    Share,
    Open,
}

impl ImageAction {
    pub fn run(self, name: String, image: Arc<Image>) {
        std::thread::spawn(move || {
            if let Err(error) = self.send(&name, &image) {
                log::error!("Android image export failed: {error}");
            }
        });
    }

    fn send(self, name: &str, image: &Image) -> Result<(), String> {
        let action = match self {
            Self::Copy => "copy",
            Self::Save => "save",
            Self::Share => "share",
            Self::Open => "open",
        };
        bridge::with_env(|env| {
            let activity = bridge::activity(env)?;
            let class = bridge::find_app_class(env, "dev.gpui.mobile.GpuiImages")?;
            let action = env.new_string(action).e()?;
            let name = env.new_string(name).e()?;
            let mime = env.new_string(image.format().mime_type()).e()?;
            let extension = env.new_string(image.format().extension()).e()?;
            let bytes = env.byte_array_from_slice(image.bytes()).e()?;
            env.call_static_method(
                &class,
                jni::jni_str!("exportImage"),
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
}
