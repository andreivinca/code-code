//! The controls a phone's screens share, the phone app's and the chat's
//! sheets alike, on gpui-kit. They take their colors from their callers, which
//! keep what they show and what tapping does. The layout helpers serve the
//! desktop's views as well.

mod controls;
mod file;
mod image;
mod menu;
mod palette;
mod rem_size;

pub use controls::*;
pub use file::{TextFile, save_bytes, save_text};
pub use image::{file_image, image_format};
pub use menu::{MENU_REM_SIZE, RoomyContextMenu, RoomyDropdownMenu, menu_entry};
pub use palette::{PALETTE_RADIUS, PalettePrompt, palette_box, palette_prompt};
pub use rem_size::{WithRemSize, with_rem_size};

#[cfg(target_os = "android")]
pub use image::android_image_actions;
