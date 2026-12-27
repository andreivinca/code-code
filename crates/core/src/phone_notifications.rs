//! Telling the user's phone that an agent waits for them while no code-code is open there:
//! a message posted to an [ntfy](https://ntfy.sh) topic, which the ntfy app on the phone
//! shows, its server the public one or the user's own. The message says only that an agent
//! waits: what it asks stays between the phone and the machine. Tapped, it opens the
//! thread in code-code by a link ([`thread_link`]).
//!
//! The settings are a JSON file beside code-code's state, which the user edits too. It is
//! read again for each message, so a change counts at once.

use std::path::Path;

use anyhow::{Context as _, ensure};
use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;

use crate::install::system_tool;
use crate::process;

/// The file's name, in the folder of the state's.
pub(crate) const FILE: &str = "phone-notifications.json";

/// What starts a link that opens a thread in code-code on the phone.
const THREAD_LINK: &str = "codecode://thread/";

/// The link that opens what waits for the user in code-code on the phone.
pub const INBOX_LINK: &str = "codecode://inbox";

/// What the phone shows.
const TITLE: &str = "code-code";
const WAITS: &str = "An agent waits for your answer";
const WORKS: &str = "Notifications from this computer work";

/// How long `curl` tries to post a message, in seconds, and how often again when the
/// server is away for the moment.
const MAX_TIME: u32 = 20;
const RETRIES: u32 = 3;

/// Whether and where a machine tells the user's phone that its agents wait.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhoneNotifications {
    pub enabled: bool,
    /// The ntfy topic's address. Who knows it can read the messages, unless the server asks
    /// for a token.
    pub address: String,
    /// The access token of a server that asks for one.
    #[serde(default)]
    pub token: Option<String>,
}

impl PhoneNotifications {
    /// What a machine starts from: nothing sent, a topic nobody can guess on the public server.
    fn first() -> Self {
        Self { enabled: false, address: format!("https://ntfy.sh/code-code-{}", Uuid::new_v4().simple()), token: None }
    }

    /// The settings `file` holds; `None` when there is no file.
    pub(crate) fn load(file: &Path) -> anyhow::Result<Option<Self>> {
        match std::fs::read(file) {
            Ok(text) => serde_json::from_slice(&text).map(Some).with_context(|| format!("{} is not as code-code writes it", file.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).with_context(|| format!("Could not read {}", file.display())),
        }
    }

    /// The settings `file` holds, written first when there is no file.
    pub(crate) fn load_or_create(file: &Path) -> anyhow::Result<Self> {
        if let Some(settings) = Self::load(file)? {
            return Ok(settings);
        }
        let settings = Self::first();
        settings.save(file)?;
        Ok(settings)
    }

    /// Write the settings to `file`, once they can be used.
    pub(crate) fn save(&self, file: &Path) -> anyhow::Result<()> {
        self.check()?;
        code_code_storage::save_json(file, self).with_context(|| format!("Could not write {}", file.display()))
    }

    /// Tell the phone that the agent of `thread` waits. Waits for the network, so call it
    /// off the engine's thread.
    pub fn tell_of(&self, thread: &str) -> anyhow::Result<()> {
        self.post(WAITS, &thread_link(thread))
    }

    /// Show on the phone that messages arrive there. Waits for the network, as
    /// [`Self::tell_of`] does.
    pub fn try_out(&self) -> anyhow::Result<()> {
        self.post(WORKS, INBOX_LINK)
    }

    fn post(&self, message: &str, link: &str) -> anyhow::Result<()> {
        self.check()?;
        let mut command = process::windowless(system_tool("curl"));
        command.args(["--disable", "--config", "-"]);
        process::output_given(command, &self.request(message, link)).context("Could not reach the phone's ntfy server")?;
        Ok(())
    }

    /// What `curl` is to post, as it reads its options from its input: the address and the
    /// token, both secrets, would show in the list of processes as arguments.
    fn request(&self, message: &str, link: &str) -> String {
        let mut options = vec![
            ("url", self.address.clone()),
            ("data", message.to_string()),
            ("header", format!("Title: {TITLE}")),
            ("header", format!("Click: {link}")),
        ];
        options.extend(self.token.as_ref().map(|token| ("header", format!("Authorization: Bearer {token}"))));
        let given: String = options.iter().map(|(name, value)| format!("{name} = {}\n", quoted(value))).collect();
        format!("fail\nsilent\nshow-error\nmax-time = {MAX_TIME}\nretry = {RETRIES}\n{given}")
    }

    fn check(&self) -> anyhow::Result<()> {
        let topic = self.address.strip_prefix("https://").or_else(|| self.address.strip_prefix("http://")).and_then(|rest| rest.split_once('/'));
        let named = topic.is_some_and(|(server, topic)| !server.is_empty() && !topic.is_empty());
        ensure!(named, "The address is that of an ntfy topic, such as https://ntfy.sh/my-topic");
        let printed = |text: &str| !text.contains(|c: char| c.is_control() || c.is_whitespace());
        ensure!(printed(&self.address) && self.token.as_deref().is_none_or(printed), "The address and the token have no spaces or line breaks");
        Ok(())
    }
}

/// `value` as `curl` reads it between quotes.
fn quoted(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The link that has the ntfy app of an Android phone listen to the topic at `address`,
/// which it shows as `name`; `None` for what is not the address of one.
pub fn subscribe_link(address: &str, name: &str) -> Option<String> {
    let (scheme, topic) = address.split_once("://")?;
    let mut link = Url::parse(&format!("ntfy://{topic}")).ok()?;
    let mut query = link.query_pairs_mut();
    match scheme {
        "https" => {}
        "http" => drop(query.append_pair("secure", "false")),
        _ => return None,
    }
    query.append_pair("display", name);
    drop(query);
    Some(link.into())
}

/// The link that opens `thread` in code-code on the phone.
pub fn thread_link(thread: &str) -> String {
    format!("{THREAD_LINK}{thread}")
}

/// The thread `link` opens, when it is one of [`thread_link`].
pub fn linked_thread(link: &str) -> Option<&str> {
    link.strip_prefix(THREAD_LINK).filter(|thread| !thread.is_empty())
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;

    use super::{FILE, PhoneNotifications, linked_thread, subscribe_link, thread_link};
    use crate::testing::Scratch;

    fn at(address: &str) -> PhoneNotifications {
        PhoneNotifications { enabled: true, address: address.into(), token: None }
    }

    #[test]
    fn a_machine_starts_with_nothing_sent_and_a_topic_of_its_own() {
        let scratch = Scratch::new("phone-notifications");
        let file = scratch.0.join(FILE);
        assert_eq!(PhoneNotifications::load(&file).unwrap(), None);
        let first = PhoneNotifications::load_or_create(&file).unwrap();
        assert!(!first.enabled);
        assert_ne!(first.address, PhoneNotifications::first().address);
        assert_eq!(PhoneNotifications::load_or_create(&file).unwrap(), first);
        std::fs::write(&file, r#"{ "enabled": true, "address": "http://home/agents" }"#).unwrap();
        assert_eq!(PhoneNotifications::load(&file).unwrap(), Some(at("http://home/agents")));
        std::fs::write(&file, "enabled").unwrap();
        assert!(PhoneNotifications::load(&file).is_err());
    }

    #[test]
    fn settings_that_cannot_be_used_are_refused() {
        let scratch = Scratch::new("phone-notifications-refused");
        let file = scratch.0.join(FILE);
        for address in ["", "ntfy.sh/topic", "https://ntfy.sh", "https://ntfy.sh/", "file:///etc/passwd", "https://ntfy.sh/a\nb"] {
            assert!(at(address).save(&file).is_err(), "{address:?}");
        }
        let token = Some("a\nurl = \"http://other\"".to_string());
        assert!(PhoneNotifications { token, ..at("https://ntfy.sh/topic") }.save(&file).is_err());
        assert!(!file.exists());
    }

    #[test]
    fn the_message_says_that_an_agent_waits_and_links_to_its_thread() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/agents", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut heard = Vec::new();
            while !String::from_utf8_lossy(&heard).ends_with(super::WAITS) {
                let mut some = [0; 1024];
                let read = stream.read(&mut some).unwrap();
                assert!(read > 0, "the request ended early");
                heard.extend_from_slice(&some[..read]);
            }
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            String::from_utf8(heard).unwrap()
        });
        let settings = PhoneNotifications { token: Some(r#"tk_"\x"#.into()), ..at(&address) };
        settings.tell_of("t1").unwrap();
        let heard = server.join().unwrap();
        assert!(heard.starts_with("POST /agents HTTP/1.1\r\n"), "{heard}");
        for header in ["Title: code-code", "Click: codecode://thread/t1", r#"Authorization: Bearer tk_"\x"#] {
            assert!(heard.contains(&format!("\r\n{header}\r\n")), "{header} in {heard}");
        }
    }

    #[test]
    fn the_ntfy_app_listens_to_the_topic_a_link_names() {
        assert_eq!(subscribe_link("https://ntfy.sh/a-1", "code-code on box").as_deref(), Some("ntfy://ntfy.sh/a-1?display=code-code+on+box"));
        assert_eq!(subscribe_link("http://home:8080/a", "me & you").as_deref(), Some("ntfy://home:8080/a?secure=false&display=me+%26+you"));
        assert_eq!(subscribe_link("file:///etc/passwd", "x"), None);
    }

    #[test]
    fn a_link_names_its_thread() {
        assert_eq!(linked_thread(&thread_link("t1")), Some("t1"));
        assert_eq!(linked_thread("codecode://thread/"), None);
        assert_eq!(linked_thread("https://ntfy.sh/t1"), None);
    }
}
