// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf: crates/loft-ui/src/host.rs, and changed: the desktop side only, connecting through agent-chat-host's bridge, with images from other computers' hosts by machine (no project icons), each machine's last connection kept for them.
//! The computer the window runs on: its settings files (`config.toml`,
//! themes), its images, and the way to `agent-chat-host`, here or on
//! another computer.
//!
//! Agentloft also builds this UI for the browser, where these calls go
//! through its daemon; the chat is desktop only, so [`IS_WEB`] is always
//! false here.

use loft_config::{Config, Paths, SettingValue};
use loft_protocol::ThreadId;
use std::path::{Path, PathBuf};

/// Running in a browser, against a daemon somewhere else.
pub const IS_WEB: bool = cfg!(target_arch = "wasm32");

/// "Not available in the browser", for panels the web client lacks.
pub const NOT_IN_BROWSER: &str = "Not available in the browser";

pub use imp::*;

/// Set each time a picture from another computer has come: views laid out
/// before it came, without its size, lay out again.
pub struct PictureArrived;

impl gpui_kit::Global for PictureArrived {}

/// Width ÷ height of an image of `size`; `None` for an empty one.
fn ratio_of(size: imagesize::ImageSize) -> Option<f32> {
    (size.width > 0 && size.height > 0).then(|| size.width as f32 / size.height as f32)
}

/// `config.toml`, parsed.
pub fn load_config(paths: &Paths) -> anyhow::Result<Config> {
    match read_to_string(&paths.config_file()) {
        Ok(text) => Ok(toml::from_str(&text)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(e.into()),
    }
}

/// Something to draw the image at `path` with, right now: the image, or
/// (in the browser, until it has been fetched) nothing visible.
pub fn image_or_blank(path: &Path, thread: Option<&ThreadId>) -> gpui_kit::ImageSource {
    /// A 1×1 transparent GIF.
    const BLANK: &[u8] = &[
        0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x01, 0x00, 0x01, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00,
        0x00, 0xff, 0xff, 0xff, 0x21, 0xf9, 0x04, 0x01, 0x00, 0x00, 0x00, 0x00, 0x2c, 0x00, 0x00,
        0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x02, 0x02, 0x44, 0x01, 0x00, 0x3b,
    ];
    thread_local! {
        static BLANK_IMAGE: std::sync::Arc<gpui_kit::Image> = std::sync::Arc::new(
            gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Gif, BLANK.to_vec()),
        );
    }
    image(path, thread).unwrap_or_else(|| BLANK_IMAGE.with(|blank| blank.clone().into()))
}

/// An image's format from its first bytes, else from its file name.
pub fn image_format(path: &Path, bytes: &[u8]) -> Option<gpui_kit::ImageFormat> {
    use gpui_kit::ImageFormat as F;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    Some(match bytes {
        [0x89, b'P', b'N', b'G', ..] => F::Png,
        [0xff, 0xd8, 0xff, ..] => F::Jpeg,
        [b'G', b'I', b'F', b'8', ..] => F::Gif,
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => F::Webp,
        [b'B', b'M', ..] => F::Bmp,
        [0, 0, 1, 0, ..] => F::Ico,
        _ => match ext.as_deref() {
            Some("svg") => F::Svg,
            Some("png") => F::Png,
            Some("jpg" | "jpeg") => F::Jpeg,
            Some("gif") => F::Gif,
            Some("webp") => F::Webp,
            Some("bmp") => F::Bmp,
            Some("ico") => F::Ico,
            Some("tif" | "tiff") => F::Tiff,
            _ if bytes
                .iter()
                .take(256)
                .skip_while(|b| b.is_ascii_whitespace())
                .take(5)
                .eq(b"<svg ".iter())
                || bytes.starts_with(b"<?xml") =>
            {
                F::Svg
            }
            _ => return None,
        },
    })
}

#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use super::*;
    use agent_chat_connect::Where;
    use loft_client::{Client, ClientEvent};
    use tokio::sync::mpsc::UnboundedReceiver;

    /// Where connection I/O runs: a small tokio runtime (ADR-0010).
    pub type Runtime = tokio::runtime::Handle;

    /// The user's home folder.
    pub fn user_home() -> PathBuf {
        std::env::home_dir().unwrap_or_else(|| "/".into())
    }

    /// Whether shortcuts use ⌘ and Apple's key symbols.
    pub fn is_mac() -> bool {
        cfg!(target_os = "macos")
    }

    pub fn read(path: &Path) -> std::io::Result<Vec<u8>> {
        std::fs::read(path)
    }

    pub fn read_to_string(path: &Path) -> std::io::Result<String> {
        std::fs::read_to_string(path)
    }

    /// Write a settings or state file, creating its folder.
    pub fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, bytes)
    }

    pub fn remove_file(path: &Path) -> std::io::Result<()> {
        std::fs::remove_file(path)
    }

    pub fn exists(path: &Path) -> bool {
        path.exists()
    }

    /// The files in `dir` (not its folders).
    pub fn list_files(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .collect()
    }

    /// Changes when the file does.
    pub fn modified(path: &Path) -> Option<std::time::SystemTime> {
        std::fs::metadata(path).and_then(|m| m.modified()).ok()
    }

    /// Set one key in `config.toml`.
    pub fn write_setting(paths: &Paths, key: &[&str], value: SettingValue) -> anyhow::Result<()> {
        loft_config::write_setting(paths, key, value)
    }

    /// Connect to the host on `place`, starting it if it isn't running.
    pub async fn connect(
        runtime: Runtime,
        place: Where,
        build: &'static str,
    ) -> anyhow::Result<(Client, UnboundedReceiver<ClientEvent>)> {
        runtime
            .spawn(async move {
                agent_chat_connect::connect(&place, loft_protocol::ClientKind::LocalUi, build).await
            })
            .await
            .map_err(|e| anyhow::anyhow!(e))?
    }

    /// Something to draw the image at `path` with. GPUI loads this
    /// computer's files itself; one in a thread on another computer (a
    /// window on an SSH host) is fetched from its daemon, and isn't ready
    /// until it has come. (`thread`: whose image it is, and whose folder a
    /// relative path is in.)
    pub fn image(path: &Path, thread: Option<&ThreadId>) -> Option<gpui_kit::ImageSource> {
        if let Some(thread) = thread
            && let Some(client) = elsewhere::client_of_thread(thread)
        {
            let key = picture_key(path, thread);
            let (path, thread) = (path.to_path_buf(), thread.clone());
            return elsewhere::picture(key, path.clone(), client, move || {
                loft_protocol::Request::ReadPath {
                    path: path.to_string_lossy().into_owned(),
                    thread_id: Some(thread),
                    offset: 0,
                }
            });
        }
        Some(path.to_path_buf().into())
    }

    /// Width ÷ height of the image at `path`, read from its header: this
    /// computer's file (cached), or the picture fetched from another
    /// computer's daemon, `None` until it has come.
    pub fn image_ratio(path: &Path, thread: Option<&ThreadId>) -> Option<f32> {
        if let Some(thread) = thread
            && elsewhere::client_of_thread(thread).is_some()
        {
            return elsewhere::picture_ratio(&picture_key(path, thread));
        }
        thread_local! {
            static RATIOS: std::cell::RefCell<std::collections::HashMap<PathBuf, Option<f32>>> =
                Default::default();
        }
        RATIOS.with(|cache| {
            *cache
                .borrow_mut()
                .entry(path.to_path_buf())
                .or_insert_with(|| ratio_of(imagesize::size(path).ok()?))
        })
    }

    /// The key a picture of `thread`'s on another computer is cached under.
    fn picture_key(path: &Path, thread: &ThreadId) -> String {
        format!("{}\u{0}{}", thread.as_str(), path.display())
    }

    /// Whether `thread` is on another computer (a window on an SSH host):
    /// its files aren't this computer's to look at.
    pub fn thread_is_elsewhere(thread: &ThreadId) -> bool {
        elsewhere::client_of_thread(thread).is_some()
    }

    /// Remember the app (to redraw when an image from another computer
    /// arrives). Call once at startup.
    pub fn init(cx: &mut gpui_kit::App) {
        elsewhere::init(cx);
    }

    /// `host`'s daemon is reached with `client` now, for as long as the
    /// returned [`Offered`] is kept. Several chats may reach the same host:
    /// the last connection offered serves its images, and when it is
    /// dropped the one offered before it serves them again.
    pub fn set_remote_client(host: &str, client: Client) -> Offered {
        Offered {
            host: host.to_owned(),
            id: elsewhere::set_client(host, client),
        }
    }

    /// A chat's connection to another computer's daemon, offered for that
    /// computer's thread images. Dropping it takes the connection back, so
    /// the connection ends with the last chat that uses it.
    #[must_use]
    pub struct Offered {
        /// The SSH host the connection reaches.
        host: String,
        /// Which of the connections offered for `host` this is.
        id: u64,
    }

    impl Drop for Offered {
        fn drop(&mut self) {
            elsewhere::take_back(&self.host, self.id);
        }
    }

    /// These threads are on SSH host `host`: their images come from its
    /// daemon.
    pub fn note_remote(host: &str, threads: impl IntoIterator<Item = ThreadId>) {
        elsewhere::note(host, threads);
    }

    /// `host` is no longer reached: its connection goes, and its threads' images
    /// are no longer asked for.
    pub fn forget_remote(host: &str) {
        elsewhere::forget(host);
    }

    /// Images from other computers' daemons (windows on SSH hosts), by
    /// whose they are.
    mod elsewhere {
        use super::*;
        use loft_protocol::{Request, Response};
        use std::cell::RefCell;
        use std::collections::HashMap;
        use std::sync::Arc;

        /// Images kept at once, in bytes, before the cache starts over.
        const MAX_IMAGE_BYTES: usize = 96 * 1024 * 1024;

        enum Picture {
            Loading,
            Ready(Arc<gpui_kit::Image>, usize),
            Missing,
        }

        #[derive(Default)]
        struct Elsewhere {
            app: Option<gpui_kit::AsyncApp>,
            /// The connections offered for each host, the last offered last,
            /// by the id each was offered under.
            clients: HashMap<String, Vec<(u64, Client)>>,
            /// The id the next connection offered gets.
            next_client: u64,
            threads: HashMap<ThreadId, String>,
            images: HashMap<String, Picture>,
            image_bytes: usize,
        }

        thread_local! {
            static ELSEWHERE: RefCell<Elsewhere> = RefCell::new(Elsewhere::default());
        }

        fn with<T>(f: impl FnOnce(&mut Elsewhere) -> T) -> T {
            ELSEWHERE.with(|e| f(&mut e.borrow_mut()))
        }

        pub fn init(cx: &mut gpui_kit::App) {
            let app = cx.to_async();
            with(|e| e.app = Some(app));
        }

        pub fn set_client(host: &str, client: Client) -> u64 {
            with(|e| {
                let id = e.next_client;
                e.next_client += 1;
                e.clients.entry(host.to_owned()).or_default().push((id, client));
                // What failed while it was away may load now.
                e.images.retain(|_, p| !matches!(p, Picture::Missing));
                id
            })
        }

        /// The connection offered for `host` under `id` is no longer offered.
        pub fn take_back(host: &str, id: u64) {
            with(|e| {
                let Some(offered) = e.clients.get_mut(host) else {
                    return;
                };
                offered.retain(|(of, _)| *of != id);
                if offered.is_empty() {
                    e.clients.remove(host);
                }
            });
        }

        pub fn forget(host: &str) {
            with(|e| {
                e.clients.remove(host);
                e.threads.retain(|_, of| of != host);
            });
        }

        pub fn note(host: &str, threads: impl IntoIterator<Item = ThreadId>) {
            with(|e| {
                for thread in threads {
                    e.threads.insert(thread, host.to_owned());
                }
            });
        }

        /// `Some` for a thread on another computer: its daemon's
        /// connection, if it is connected.
        pub fn client_of_thread(thread: &ThreadId) -> Option<Option<Client>> {
            with(|e| {
                let host = e.threads.get(thread)?;
                Some(e.clients.get(host).and_then(|offered| offered.last()).map(|(_, client)| client.clone()))
            })
        }

        /// Width ÷ height of the picture cached under `key`, once it has
        /// come.
        pub fn picture_ratio(key: &str) -> Option<f32> {
            with(|e| match e.images.get(key) {
                Some(Picture::Ready(image, _)) => ratio_of(imagesize::blob_size(image.bytes()).ok()?),
                _ => None,
            })
        }

        /// The picture cached under `key`; if there is none yet, `request`
        /// is sent for it and the windows redraw when it arrives.
        pub fn picture(
            key: String,
            name: PathBuf,
            client: Option<Client>,
            request: impl FnOnce() -> Request,
        ) -> Option<gpui_kit::ImageSource> {
            let cached = with(|e| match e.images.get(&key) {
                Some(Picture::Ready(image, _)) => Some(Some(image.clone())),
                Some(Picture::Loading | Picture::Missing) => Some(None),
                None => None,
            });
            if let Some(found) = cached {
                return found.map(Into::into);
            }
            let (Some(client), Some(app)) = (client, with(|e| e.app.clone())) else {
                return None;
            };
            with(|e| e.images.insert(key.clone(), Picture::Loading));
            let pending = client.request(request());
            app.spawn(async move |cx| {
                let picture = match pending.await {
                    Ok(Response::File { file }) if !file.truncated => {
                        let name = if name.as_os_str().is_empty() {
                            PathBuf::from(&file.abs_path)
                        } else {
                            name
                        };
                        match image_format(&name, &file.bytes.0) {
                            Some(format) => {
                                let len = file.bytes.0.len();
                                Picture::Ready(
                                    Arc::new(gpui_kit::Image::from_bytes(format, file.bytes.0)),
                                    len,
                                )
                            }
                            None => Picture::Missing,
                        }
                    }
                    _ => Picture::Missing,
                };
                with(|e| {
                    if let Picture::Ready(_, len) = &picture {
                        if e.image_bytes + len > MAX_IMAGE_BYTES {
                            e.images.retain(|_, p| !matches!(p, Picture::Ready(..)));
                            e.image_bytes = 0;
                        }
                        e.image_bytes += len;
                    }
                    e.images.insert(key, picture);
                });
                cx.update(|cx| {
                    cx.set_global(PictureArrived);
                    cx.refresh_windows();
                });
            })
            .detach();
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_are_read_from_the_bytes_first() {
        use gpui_kit::ImageFormat as F;
        let png = [0x89, b'P', b'N', b'G', 0x0d, 0x0a];
        // A PNG named .jpg is still a PNG.
        assert_eq!(image_format(Path::new("shot.jpg"), &png), Some(F::Png));
        assert_eq!(
            image_format(Path::new("x"), &[0xff, 0xd8, 0xff, 0xe0]),
            Some(F::Jpeg)
        );
        assert_eq!(
            image_format(Path::new("logo.svg"), b"<svg xmlns='x'/>"),
            Some(F::Svg)
        );
        assert_eq!(
            image_format(Path::new("noext"), b"  <svg xmlns='x'/>"),
            Some(F::Svg)
        );
        assert_eq!(image_format(Path::new("notes.txt"), b"hello"), None);
    }
}
