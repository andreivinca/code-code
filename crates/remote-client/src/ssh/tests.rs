//! SSH against an OpenSSH server of the test's own: its sshd on a free port of
//! this computer, with a host key and an `authorized_keys` of its own, signing
//! in as the user running the tests.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use code_code_remote_protocol::PROTOCOL;
use code_code_remote_protocol::codec::Codec;
use futures::{SinkExt as _, StreamExt as _};
use serde_json::json;
use tokio::io::AsyncBufReadExt as _;
use tokio_util::codec::{FramedRead, FramedWrite};

use super::*;

/// Why the tests are left out of a plain `cargo test`.
const NEEDS_SSHD: &str = "needs OpenSSH's sshd: cargo test -p code-code-remote-client -- --ignored";

/// An sshd of the test's own, stopped when dropped. Its sessions have folders
/// of their own for what a running code-code publishes, so they never find the
/// one of the user running the tests.
struct Sshd {
    dir: tempfile::TempDir,
    process: Child,
    /// Its host key's public half.
    host_key: PathBuf,
    target: Target,
}

impl Drop for Sshd {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Sshd {
    /// A server that lets in whoever holds one of `authorized`.
    fn start(authorized: &[&DeviceKey]) -> Self {
        let sshd = ["/usr/sbin/sshd", "/usr/bin/sshd"].into_iter().map(Path::new).find(|path| path.exists()).expect(NEEDS_SSHD);
        let dir = tempfile::tempdir().unwrap();
        let host_key = dir.path().join("host_key");
        let made = Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-f"]).arg(&host_key).status().unwrap();
        assert!(made.success());
        let keys: Vec<String> = authorized.iter().map(|key| key.authorized_key("test").unwrap()).collect();
        std::fs::write(dir.path().join("authorized_keys"), keys.join("\n")).unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let config = format!(
            "Port {port}\nListenAddress 127.0.0.1\nHostKey {}\nAuthorizedKeysFile {}\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nStrictModes no\nUsePAM no\nPidFile none\nSetEnv XDG_RUNTIME_DIR={} XDG_DATA_HOME={}\n",
            host_key.display(),
            dir.path().join("authorized_keys").display(),
            dir.path().join("run").display(),
            dir.path().join("data").display()
        );
        std::fs::write(dir.path().join("sshd_config"), config).unwrap();
        let process = Command::new(sshd).arg("-D").arg("-f").arg(dir.path().join("sshd_config")).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
            assert!(std::time::Instant::now() < deadline, "sshd didn't start");
            std::thread::sleep(Duration::from_millis(20));
        }
        let user = std::env::var("USER").or_else(|_| std::env::var("LOGNAME")).unwrap();
        let target = Target { host: "127.0.0.1".into(), port, user };
        Self { dir, process, host_key: host_key.with_extension("pub"), target }
    }

    /// Say that a code-code runs there, taking connections at `endpoint`.
    fn publish(&self, endpoint: &Endpoint) {
        let folder = self.dir.path().join("run").join("code-code");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("remote.json"), serde_json::to_string(endpoint).unwrap()).unwrap();
    }

    /// The fingerprint of its host key, as `ssh-keygen -lf` shows it.
    fn fingerprint(&self) -> String {
        let listed = Command::new("ssh-keygen").arg("-lf").arg(&self.host_key).output().unwrap();
        String::from_utf8(listed.stdout).unwrap().split_whitespace().nth(1).unwrap().to_owned()
    }
}

/// Signing in as `key` alone.
fn as_device(key: &DeviceKey) -> Credentials<'_> {
    Credentials { key, name: "test", password: None }
}

/// Where banners go that a test doesn't read.
fn unread() -> mpsc::UnboundedSender<String> {
    mpsc::unbounded_channel().0
}

#[tokio::test]
#[ignore = "needs OpenSSH's sshd: cargo test -p code-code-remote-client -- --ignored"]
async fn a_new_machine_is_trusted_and_its_fingerprint_given_to_keep() {
    let key = DeviceKey::generate().unwrap();
    let sshd = Sshd::start(&[&key]);
    let (mut stream, _, fingerprint) = exec(&sshd.target, as_device(&key), None, "cat", unread()).await.unwrap();
    assert_eq!(fingerprint, sshd.fingerprint());
    stream.write_all(b"ping\n").await.unwrap();
    let mut echoed = [0u8; 5];
    stream.read_exact(&mut echoed).await.unwrap();
    assert_eq!(&echoed, b"ping\n");
}

#[tokio::test]
#[ignore = "needs OpenSSH's sshd: cargo test -p code-code-remote-client -- --ignored"]
async fn a_changed_host_key_is_refused() {
    let key = DeviceKey::generate().unwrap();
    let sshd = Sshd::start(&[&key]);
    let pinned = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    let err = exec(&sshd.target, as_device(&key), Some(pinned), "cat", unread()).await.err().unwrap();
    assert_eq!(err.downcast_ref::<Untrusted>(), Some(&Untrusted { fingerprint: sshd.fingerprint(), pinned: pinned.into() }));
    assert!(err.to_string().contains("changed"));
}

#[tokio::test]
#[ignore = "needs OpenSSH's sshd: cargo test -p code-code-remote-client -- --ignored"]
async fn a_device_the_machine_does_not_list_needs_the_password() {
    let listed = DeviceKey::generate().unwrap();
    let sshd = Sshd::start(&[&listed]);
    let other = DeviceKey::generate().unwrap();
    let err = exec(&sshd.target, as_device(&other), None, "cat", unread()).await.err().unwrap();
    assert_eq!(err.downcast_ref::<PasswordNeeded>(), Some(&PasswordNeeded { refused: false, fingerprint: sshd.fingerprint() }), "{err:#}");
}

#[tokio::test]
#[ignore = "needs OpenSSH's sshd: cargo test -p code-code-remote-client -- --ignored"]
async fn a_machine_without_code_code_says_so() {
    let key = DeviceKey::generate().unwrap();
    let sshd = Sshd::start(&[&key]);
    let err = connect(&sshd.target, as_device(&key), Some(&sshd.fingerprint()), "no-such-program-code-code-test", &Caller::named("me@phone"), unread()).await.err().unwrap().to_string();
    assert!(err.contains("isn't on the PATH"), "{err}");
}

#[tokio::test]
#[ignore = "needs OpenSSH's sshd: cargo test -p code-code-remote-client -- --ignored"]
async fn the_code_code_running_there_is_reached_at_its_port() {
    let key = DeviceKey::generate().unwrap();
    let sshd = Sshd::start(&[&key]);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    sshd.publish(&Endpoint { port: listener.local_addr().unwrap().port(), token: "t0ken".into() });
    let running = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let (input, output) = tokio::io::split(stream);
        let mut input = tokio::io::BufReader::new(input);
        let mut token = String::new();
        input.read_line(&mut token).await.unwrap();
        let mut heard = FramedRead::new(input, Codec::default());
        let mut says = FramedWrite::new(output, Codec::default());
        let hello = heard.next().await.unwrap().unwrap();
        says.send(json!({ "Welcome": { "version": "test", "frontend": 1, "computer": "me@running", "protocol": PROTOCOL } })).await.unwrap();
        (token, hello, heard)
    });
    let reached = connect(&sshd.target, as_device(&key), Some(&sshd.fingerprint()), "no-such-program-code-code-test", &Caller::named("me@phone"), unread()).await.unwrap();
    assert_eq!(reached.session.welcome().computer, "me@running");
    let (token, hello, _heard) = running.await.unwrap();
    assert_eq!(token, "t0ken\n");
    assert_eq!(hello["Hello"]["protocol"], json!(PROTOCOL));
    assert_eq!(hello["Hello"]["computer"], "me@phone");
}

/// A server that lets a device in by its address, saying where it is approved, as
/// Tailscale SSH does: it takes neither a key nor a password.
struct KnowsAddresses;

/// What it says before it lets the device in.
const APPROVE: &str = "# To authenticate, visit: https://login.example.com/a/1";

impl russh::server::Handler for KnowsAddresses {
    type Error = russh::Error;

    async fn authentication_banner(&mut self) -> Result<Option<String>, Self::Error> {
        Ok(Some(APPROVE.to_owned()))
    }

    async fn auth_none(&mut self, _: &str) -> Result<russh::server::Auth, Self::Error> {
        Ok(russh::server::Auth::Accept)
    }
}

#[tokio::test]
async fn a_machine_that_knows_the_device_by_its_address_lets_it_in_and_its_banner_is_heard() {
    let key = DeviceKey::generate().unwrap();
    let mut config = russh::server::Config::default();
    config.keys = vec![DeviceKey::generate().unwrap().0];
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = Target { host: "127.0.0.1".into(), port: listener.local_addr().unwrap().port(), user: "me".into() };
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        russh::server::run_stream(Arc::new(config), stream, KnowsAddresses).await.unwrap().await
    });
    let (banners, mut said) = mpsc::unbounded_channel();
    let signed_in = tokio::time::timeout(Duration::from_secs(10), sign_in(&target, as_device(&key), None, banners)).await;
    signed_in.expect("the device wasn't let in").unwrap();
    assert_eq!(said.try_recv().as_deref(), Ok(APPROVE));
}

/// `authorized_keys` in `home` after [`ADD_KEY`] read `line`.
fn add_key_in(home: &Path, line: &str) -> String {
    let mut adding = Command::new("sh").arg("-c").arg(ADD_KEY).env("HOME", home).stdin(Stdio::piped()).spawn().unwrap();
    std::io::Write::write_all(adding.stdin.as_mut().unwrap(), format!("{line}\n").as_bytes()).unwrap();
    assert!(adding.wait().unwrap().success());
    std::fs::read_to_string(home.join(".ssh/authorized_keys")).unwrap()
}

#[test]
fn the_key_is_added_once_on_a_line_of_its_own() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(add_key_in(home.path(), "ssh-ed25519 AAAA phone"), "ssh-ed25519 AAAA phone\n");
    assert_eq!(add_key_in(home.path(), "ssh-ed25519 AAAA phone"), "ssh-ed25519 AAAA phone\n");
    std::fs::write(home.path().join(".ssh/authorized_keys"), "ssh-ed25519 BBBB laptop").unwrap();
    assert_eq!(add_key_in(home.path(), "ssh-ed25519 AAAA phone"), "ssh-ed25519 BBBB laptop\nssh-ed25519 AAAA phone\n");
}

#[test]
fn a_device_key_keeps_as_text() {
    let key = DeviceKey::generate().unwrap();
    let kept = DeviceKey::from_openssh(&key.to_openssh().unwrap()).unwrap();
    assert_eq!(kept.authorized_key("phone").unwrap(), key.authorized_key("phone").unwrap());
    assert!(key.authorized_key("phone").unwrap().starts_with("ssh-ed25519 "));
    assert!(key.authorized_key("phone").unwrap().ends_with(" phone"));
}
