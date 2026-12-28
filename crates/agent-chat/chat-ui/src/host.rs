// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf: crates/loft-ui/src/host.rs, and changed: the desktop side only, connecting through agent-chat-host's bridge, with images from other computers' hosts by machine (no project icons), each machine's last connection kept for them. Updated through 20186eb8.
//! Connect to the chat host and load images from local and remote threads.

use loft_protocol::ThreadId;
use std::path::{Path, PathBuf};

/// Running in a browser, against a daemon somewhere else.
pub const IS_WEB: bool = cfg!(target_arch = "wasm32");

pub use imp::*;

/// Set each time a picture from another computer has come: views laid out
/// before it came, without its size, lay out again.
pub struct PictureArrived;

impl gpui_kit::Global for PictureArrived {}

/// Width ÷ height of an image of `size`; `None` for an empty one.
fn ratio_of(size: imagesize::ImageSize) -> Option<f32> {
    (size.width > 0 && size.height > 0).then_some(size.width as f32 / size.height as f32)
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

pub use code_code_touch_kit::image_format;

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

    pub(crate) fn remote_image(path: &Path, thread: &ThreadId) -> Option<std::sync::Arc<gpui_kit::Image>> {
        elsewhere::cached_image(&picture_key(path, thread))
    }

    /// Width ÷ height of the image at `path`, read from its header: this
    /// computer's file (cached), or the picture fetched from another
    /// computer's daemon, `None` until it has come.
    pub fn image_ratio(path: &Path, thread: Option<&ThreadId>) -> Option<f32> {
        if let Some(thread) = thread
            && elsewhere::client_of_thread(thread).is_some()
        {
            return ratio_of(imagesize::blob_size(remote_image(path, thread)?.bytes()).ok()?);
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
            /// Counts the connections that came and went: a picture asked for
            /// before the last of them is asked for again.
            generation: u64,
        }

        impl Elsewhere {
            /// A connection came or went: what failed or was on its way is
            /// asked for again, so no picture stays blank for a lost answer.
            fn connections_changed(&mut self) {
                self.generation += 1;
                self.images.retain(|_, p| matches!(p, Picture::Ready(..)));
            }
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
                e.connections_changed();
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
                e.connections_changed();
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

        /// The picture cached under `key`, once it has
        /// come.
        pub fn cached_image(key: &str) -> Option<Arc<gpui_kit::Image>> {
            with(|e| match e.images.get(key) {
                Some(Picture::Ready(image, _)) => Some(image.clone()),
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
            let generation = with(|e| {
                e.images.insert(key.clone(), Picture::Loading);
                e.generation
            });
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
                    Err(err) => {
                        tracing::warn!(%err, path = %name.display(), "remote image fetch failed");
                        Picture::Missing
                    }
                    Ok(_) => Picture::Missing,
                };
                let is_current = with(|e| {
                    if !matches!(picture, Picture::Ready(..)) && e.generation != generation {
                        return false;
                    }
                    if let Picture::Ready(_, len) = &picture {
                        if e.image_bytes + len > MAX_IMAGE_BYTES {
                            e.images.retain(|_, p| !matches!(p, Picture::Ready(..)));
                            e.image_bytes = 0;
                        }
                        e.image_bytes += len;
                    }
                    e.images.insert(key, picture);
                    true
                });
                if is_current {
                    cx.update(|cx| {
                        cx.set_global(PictureArrived);
                        cx.refresh_windows();
                    });
                }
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
