//! Files the user saves out of the app.

use gpui_kit::{App, Result, Task};

/// A text to save in a file.
pub struct TextFile {
    /// The name it is saved as, unless the user names it otherwise.
    pub name: String,
    pub mime_type: &'static str,
    pub extension: &'static str,
    pub text: String,
}

/// Save `file` where the user picks. Fails when it couldn't be written; Android says
/// itself how it went.
#[cfg(target_os = "android")]
pub fn save_text(file: TextFile, _: &mut App) -> Task<Result<()>> {
    gpui_mobile::android::files::save(file.name, file.mime_type, file.extension, file.text.into_bytes());
    Task::ready(Ok(()))
}

/// Save `file` where the user picks. Fails when it couldn't be written; Android says
/// itself how it went.
#[cfg(not(target_os = "android"))]
pub fn save_text(file: TextFile, cx: &mut App) -> Task<Result<()>> {
    save_bytes(file.name, file.text.into_bytes(), cx)
}

/// Save a copy under its original name, including files with no extension.
#[cfg(target_os = "android")]
pub fn save_bytes(name: String, bytes: std::sync::Arc<[u8]>, _: &mut App) -> Task<Result<()>> {
    gpui_mobile::android::files::save_original(name, bytes);
    Task::ready(Ok(()))
}

#[cfg(not(target_os = "android"))]
pub fn save_bytes(name: String, bytes: impl AsRef<[u8]> + Send + 'static, cx: &mut App) -> Task<Result<()>> {
    use gpui_kit::AppContext as _;

    let home = std::env::home_dir().unwrap_or_default();
    let downloads = home.join("Downloads");
    let directory = match downloads.is_dir() {
        true => downloads,
        false => home,
    };
    let picked = cx.prompt_for_new_path(&directory, Some(&name));
    cx.background_spawn(async move {
        if let Some(path) = picked.await?? {
            std::fs::write(path, bytes)?;
        }
        Ok(())
    })
}
