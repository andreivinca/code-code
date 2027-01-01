//! Reaching another machine's code-code over SSH from inside the app, since a
//! phone has no `ssh` to run: the connection, its host key trusted the first
//! time and refused once it changes, a key of this device to sign in with
//! (added to the account with its password the first time, as `ssh-copy-id`
//! does); then, as the desktop reaches it, the code-code running there at its
//! own port (as `ssh -W` carries it), or else code-code run there as the relay
//! without a terminal, its stdin and stdout carried as a byte stream.

use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use code_code_core::plugin::remote::Caller;
use code_code_remote_protocol::RELAY_ARG;
use code_code_remote_protocol::endpoint::Endpoint;
use code_code_remote_protocol::shell::{PROBE, Shell, says_program_missing};
use russh::client::{self, Handle, Msg};
use russh::keys::ssh_key::LineEnding;
use russh::keys::ssh_key::private::{Ed25519Keypair, KeypairData};
use russh::keys::{HashAlg, PrivateKey, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh::{Channel, ChannelMsg, Disconnect};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _, DuplexStream};
use tokio::sync::mpsc;

use crate::session::{Event, Session, TurnedAway};

/// How long the machine has to answer before it counts as unreachable.
const CONNECT: Duration = Duration::from_secs(15);

/// How long the code-code running there has to answer at its port, before its
/// relay is run instead.
const RUNNING_ANSWERS: Duration = Duration::from_secs(15);

/// How often a quiet connection checks the machine is still there, and how many
/// checks may go unanswered before it counts as gone.
const KEEPALIVE: Duration = Duration::from_secs(15);
const KEEPALIVE_MISSES: usize = 3;

/// How many bytes wait in the stream between the session and the SSH channel.
const BUFFER: usize = 256 * 1024;

/// How much of what the program says on stderr is kept, to say why it failed.
const STDERR_KEPT: usize = 4 * 1024;

/// The exit status of a shell that found no such program.
const NOT_FOUND: u32 = 127;

/// What adds the key line it reads on stdin to the account's
/// `~/.ssh/authorized_keys` unless the file has it, after a newline when the
/// file's last line has none, as `ssh-copy-id` does. Run by `sh`, whatever the
/// account's shell; on a machine without one (Windows) it fails.
const ADD_KEY: &str = r#"sh -c 'umask 077; mkdir -p ~/.ssh && f=~/.ssh/authorized_keys && touch "$f" && read -r key && { grep -qxF "$key" "$f" || { if test -s "$f" && test -n "$(tail -c1 "$f")"; then echo >> "$f"; fi; echo "$key" >> "$f"; }; }'"#;

/// An account on another machine, as SSH reaches it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub host: String,
    pub port: u16,
    pub user: String,
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.port == 22 {
            write!(f, "{}@{}", self.user, self.host)
        } else {
            write!(f, "{}@{}:{}", self.user, self.host, self.port)
        }
    }
}

/// The machine showed another host key than the one trusted for it since the
/// first connection: it was reinstalled, or someone is in between. The user
/// trusts the new key only once they know why it changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Untrusted {
    /// The fingerprint of the key it showed (`SHA256:…`).
    pub fingerprint: String,
    /// The fingerprint trusted for it.
    pub pinned: String,
}

impl fmt::Display for Untrusted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "The machine's host key changed: it was {}, it is now {}. Connect only once you know why.", self.pinned, self.fingerprint)
    }
}

impl std::error::Error for Untrusted {}

/// The machine doesn't list this device's key for the account yet: its
/// password, once, signs the device in and adds the key, as `ssh` asks for it
/// and `ssh-copy-id` adds a key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PasswordNeeded {
    /// A password was given, and the machine refused it.
    pub refused: bool,
    /// The fingerprint of the host key the machine showed while asking: the
    /// password goes only to a machine showing this key.
    pub fingerprint: String,
}

impl fmt::Display for PasswordNeeded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.refused {
            true => write!(f, "The machine refused the password."),
            false => write!(f, "The machine doesn't know this device yet: sign in with the account's password once."),
        }
    }
}

impl std::error::Error for PasswordNeeded {}

/// How this device signs in to an account.
#[derive(Clone, Copy)]
pub struct Credentials<'a> {
    pub key: &'a DeviceKey,
    /// What the key's line in `authorized_keys` ends with, for the user to know it there.
    pub name: &'a str,
    /// The account's password, for a machine that doesn't list the key yet;
    /// signed in with it, the device adds its key there.
    pub password: Option<&'a str>,
}

/// A machine's code-code reached.
pub struct Reached {
    pub session: Session,
    /// What the code-code says unasked.
    pub events: mpsc::UnboundedReceiver<Event>,
    /// The fingerprint of the host key the machine showed, to trust from now on.
    pub fingerprint: String,
}

/// This device's key, which signs it in to the machines that list its public
/// key in `~/.ssh/authorized_keys`.
#[derive(Clone)]
pub struct DeviceKey(PrivateKey);

impl DeviceKey {
    /// A new Ed25519 key.
    pub fn generate() -> Result<Self> {
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).map_err(|err| anyhow!("no randomness for a key: {err}"))?;
        let pair = Ed25519Keypair::from_seed(&seed);
        Ok(Self(PrivateKey::new(KeypairData::Ed25519(pair), "")?))
    }

    /// The key saved as `text`, in OpenSSH's format.
    pub fn from_openssh(text: &str) -> Result<Self> {
        Ok(Self(PrivateKey::from_openssh(text).context("not an OpenSSH private key")?))
    }

    /// The key in OpenSSH's format, to keep.
    pub fn to_openssh(&self) -> Result<String> {
        Ok(self.0.to_openssh(LineEnding::LF)?.to_string())
    }

    /// The line that lets this device in, for `~/.ssh/authorized_keys`, ending
    /// with `name` so the user knows it later.
    pub fn authorized_key(&self, name: &str) -> Result<String> {
        let mut public = self.0.public_key().clone();
        public.set_comment(name);
        Ok(public.to_openssh()?)
    }

    /// The fingerprint of its public part, the same for as long as the device keeps the key.
    pub fn fingerprint(&self) -> String {
        self.0.public_key().fingerprint(HashAlg::Sha256).to_string()
    }
}

/// Connect to the code-code of `target` as this device (`credentials`), its
/// host key the one trusted for it (`pinned`, a fingerprint; any the first
/// time), as the desktop does: straight to the code-code running there, at the
/// port its endpoint file gives, else through `program` run there as the relay
/// ([`RELAY_ARG`]), which starts one. That code-code hears that this device is `own`.
/// What the machine says for the user to
/// read while it signs the device in goes to `banners`. Fails with
/// [`Untrusted`] when the machine shows another key, with [`PasswordNeeded`]
/// when it doesn't let the device in.
pub async fn connect(target: &Target, credentials: Credentials<'_>, pinned: Option<&str>, program: &str, own: &Caller, banners: mpsc::UnboundedSender<String>) -> Result<Reached> {
    let (handle, fingerprint) = sign_in(target, credentials, pinned, banners).await?;
    let handle = Arc::new(handle);
    let shell = Shell::of(&output(&handle, PROBE).await?);
    if let Some(endpoint) = endpoint(&handle, shell).await {
        match direct(&handle, &endpoint, own).await {
            Ok((session, events)) => return Ok(Reached { session, events, fingerprint }),
            Err(err) if err.is::<TurnedAway>() => return Err(err),
            Err(err) => tracing::info!("the code-code running on {target} didn't take the connection, so its relay is run: {err:#}"),
        }
    }
    let (stream, said) = run(handle, &format!("{} {RELAY_ARG}", shell.command(program))).await?;
    match Session::connect(stream, own).await {
        Ok((session, events)) => Ok(Reached { session, events, fingerprint }),
        Err(err) if err.is::<TurnedAway>() => Err(err),
        Err(err) => Err(said.explain(err, target, program).await),
    }
}

/// Run `command` on `target` as this device, without a terminal: its stdin
/// and stdout as a byte stream, what it says besides, and the fingerprint of
/// the host key the machine showed; `banners` as for [`connect`].
pub async fn exec(target: &Target, credentials: Credentials<'_>, pinned: Option<&str>, command: &str, banners: mpsc::UnboundedSender<String>) -> Result<(DuplexStream, Said, String)> {
    let (handle, fingerprint) = sign_in(target, credentials, pinned, banners).await?;
    let (stream, said) = run(Arc::new(handle), command).await?;
    Ok((stream, said, fingerprint))
}

/// Where the code-code running on `handle`'s machine takes connections, read
/// in the words of its `shell`; `None` when none runs there.
async fn endpoint(handle: &Handle<Handler>, shell: Shell) -> Option<Endpoint> {
    let text = output(handle, shell.read_endpoint()).await.ok()?;
    serde_json::from_str(text.trim()).ok()
}

/// The code-code running on `handle`'s machine, at its `endpoint`: a channel
/// to its port, as `ssh -W` opens one, saying its token first, then hello from `own`.
async fn direct(handle: &Arc<Handle<Handler>>, endpoint: &Endpoint, own: &Caller) -> Result<(Session, mpsc::UnboundedReceiver<Event>)> {
    let channel = handle.channel_open_direct_tcpip("127.0.0.1", u32::from(endpoint.port), "127.0.0.1", 0).await.context("the machine didn't open its code-code's port")?;
    let (mut stream, _) = carry(handle.clone(), channel);
    stream.write_all(endpoint.greeting().as_bytes()).await?;
    tokio::time::timeout(RUNNING_ANSWERS, Session::connect(stream, own)).await.map_err(|_| anyhow!("the code-code running there didn't answer in time"))?
}

/// What `command` printed on `handle`'s machine, once it ended well.
async fn output(handle: &Handle<Handler>, command: &str) -> Result<String> {
    let mut channel = handle.channel_open_session().await.context("the machine didn't open a session")?;
    channel.exec(true, command).await?;
    let (mut printed, mut said, mut status) = (Vec::new(), Vec::new(), None);
    while let Some(message) = channel.wait().await {
        match message {
            ChannelMsg::Data { data } => printed.extend_from_slice(&data),
            ChannelMsg::ExtendedData { data, ext: 1 } => said.extend_from_slice(&data),
            ChannelMsg::ExitStatus { exit_status } => status = Some(exit_status),
            _ => {}
        }
    }
    match status {
        Some(0) => Ok(String::from_utf8_lossy(&printed).into_owned()),
        _ => Err(anyhow!("`{command}` failed there: {}", String::from_utf8_lossy(&said).trim())),
    }
}

/// Run `command` on `handle`'s machine, without a terminal: its stdin and
/// stdout as a byte stream, and what it says besides.
async fn run(handle: Arc<Handle<Handler>>, command: &str) -> Result<(DuplexStream, Said)> {
    let channel = handle.channel_open_session().await.context("the machine didn't open a session")?;
    channel.exec(true, command).await.context("the machine didn't run code-code")?;
    Ok(carry(handle, channel))
}

/// `channel`'s data as a byte stream, and what the program at its other end
/// says besides; the connection (`handle`) lasts while the channel does.
fn carry(handle: Arc<Handle<Handler>>, channel: Channel<Msg>) -> (DuplexStream, Said) {
    let (mut reading, writing) = channel.split();
    let (ours, theirs) = tokio::io::duplex(BUFFER);
    let (mut from_session, mut to_session) = tokio::io::split(theirs);
    let said = Said::default();
    let output = said.clone();
    tokio::spawn(async move {
        // The connection lasts as long as the program's output comes.
        let _handle = handle;
        while let Some(message) = reading.wait().await {
            match message {
                ChannelMsg::Data { data } => {
                    if to_session.write_all(&data).await.is_err() {
                        break;
                    }
                }
                ChannelMsg::ExtendedData { data, ext: 1 } => {
                    output.stderr(&data);
                }
                ChannelMsg::ExitStatus { exit_status } => {
                    output.exit(exit_status);
                }
                // Its exit status comes after the end of its output.
                ChannelMsg::Eof => {
                    let _ = to_session.shutdown().await;
                }
                ChannelMsg::Close => {
                    break;
                }
                _ => {}
            }
        }
        let _ = to_session.shutdown().await;
        output.ended();
    });
    tokio::spawn(async move {
        let mut buffer = vec![0u8; 32 * 1024];
        loop {
            match from_session.read(&mut buffer).await {
                Ok(0) | Err(_) => {
                    break;
                }
                Ok(read) => {
                    if writing.data_bytes(buffer[..read].to_vec()).await.is_err() {
                        return;
                    }
                }
            }
        }
        let _ = writing.eof().await;
    });
    (ours, said)
}

/// The SSH connection to `target`, signed in as this device with its key, or
/// with the password, which adds the key; and the fingerprint of the host key
/// the machine showed. As `ssh` does, it first asks to be let in without
/// either: Tailscale SSH knows the device by its network address, and answers
/// once the user approved it at the link it gives in a banner, when it wants that.
async fn sign_in(target: &Target, credentials: Credentials<'_>, pinned: Option<&str>, banners: mpsc::UnboundedSender<String>) -> Result<(Handle<Handler>, String)> {
    let mut config = client::Config::default();
    config.keepalive_interval = Some(KEEPALIVE);
    config.keepalive_max = KEEPALIVE_MISSES;
    let handler = Handler { pinned: pinned.map(str::to_owned), shown: Arc::default(), banners };
    let shown = handler.shown.clone();
    let connecting = client::connect(Arc::new(config), (target.host.as_str(), target.port), handler);
    let connected = tokio::time::timeout(CONNECT, connecting).await.map_err(|_| anyhow!("{} didn't answer in time", target.host))?;
    let mut handle = match connected {
        Ok(handle) => handle,
        Err(err) => {
            let shown = lock(&shown).clone();
            return match (shown, pinned) {
                (Some(fingerprint), Some(pinned)) if pinned != fingerprint => Err(Untrusted { fingerprint, pinned: pinned.to_owned() }.into()),
                _ => Err(anyhow!(err).context(format!("couldn't reach {}", target.host))),
            };
        }
    };
    let fingerprint = lock(&shown).clone().ok_or_else(|| anyhow!("{} showed no host key", target.host))?;
    if handle.authenticate_none(target.user.clone()).await?.success() {
        return Ok((handle, fingerprint));
    }
    let hash = handle.best_supported_rsa_hash().await?.flatten();
    let by_key = handle.authenticate_publickey(target.user.clone(), PrivateKeyWithHashAlg::new(Arc::new(credentials.key.0.clone()), hash)).await?;
    if by_key.success() {
        return Ok((handle, fingerprint));
    }
    let Some(password) = credentials.password else {
        let _ = handle.disconnect(Disconnect::ByApplication, "", "en").await;
        return Err(PasswordNeeded { refused: false, fingerprint }.into());
    };
    if !handle.authenticate_password(target.user.clone(), password).await?.success() {
        let _ = handle.disconnect(Disconnect::ByApplication, "", "en").await;
        return Err(PasswordNeeded { refused: true, fingerprint }.into());
    }
    if let Err(err) = add_key(&handle, credentials).await {
        tracing::warn!("couldn't add this device's key to {target}, which asks for the password again next time: {err:#}");
    }
    Ok((handle, fingerprint))
}

/// Add this device's key to the account signed in to on `handle` ([`ADD_KEY`]),
/// so it signs in with the key from now on.
async fn add_key(handle: &Handle<Handler>, credentials: Credentials<'_>) -> Result<()> {
    let line = credentials.key.authorized_key(credentials.name)?;
    let mut channel = handle.channel_open_session().await?;
    channel.exec(true, ADD_KEY).await?;
    channel.data(format!("{line}\n").as_bytes()).await?;
    channel.eof().await?;
    while let Some(message) = channel.wait().await {
        if let ChannelMsg::ExitStatus { exit_status } = message {
            return match exit_status {
                0 => Ok(()),
                status => Err(anyhow!("adding the key ended with status {status}")),
            };
        }
    }
    bail!("adding the key ended without a status")
}

/// Trusts the machine's host key when it is the one pinned for it, or when
/// none is yet, and remembers which key it showed; passes its banners on.
struct Handler {
    pinned: Option<String>,
    shown: Arc<Mutex<Option<String>>>,
    /// Where what the machine says before it lets the device in goes, for the user to read.
    banners: mpsc::UnboundedSender<String>,
}

impl client::Handler for Handler {
    type Error = russh::Error;

    async fn auth_banner(&mut self, banner: &str, _: &mut client::Session) -> Result<(), Self::Error> {
        let _ = self.banners.send(banner.trim().to_owned());
        Ok(())
    }

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = key else {
            return Ok(false);
        };
        let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
        let trusted = self.pinned.as_deref().is_none_or(|pinned| pinned == fingerprint);
        *lock(&self.shown) = Some(fingerprint);
        Ok(trusted)
    }
}

/// What a program run over SSH said besides its output, and how it ended.
#[derive(Clone, Default)]
pub struct Said(Arc<Mutex<SaidSoFar>>);

#[derive(Default)]
struct SaidSoFar {
    /// The end of what it said on stderr.
    stderr: Vec<u8>,
    exit: Option<u32>,
    /// Its output has ended.
    ended: bool,
}

impl Said {
    fn stderr(&self, data: &[u8]) {
        let mut said = lock(&self.0);
        said.stderr.extend_from_slice(data);
        let over = said.stderr.len().saturating_sub(STDERR_KEPT);
        said.stderr.drain(..over);
    }

    fn exit(&self, status: u32) {
        lock(&self.0).exit = Some(status);
    }

    fn ended(&self) {
        lock(&self.0).ended = true;
    }

    /// `err`, which ended the connection to `target`, where `program` ran,
    /// with what it said, once it has said all of it (or a moment has passed).
    async fn explain(&self, err: anyhow::Error, target: &Target, program: &str) -> anyhow::Error {
        for _ in 0..20 {
            if lock(&self.0).ended {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let said = lock(&self.0);
        let stderr = String::from_utf8_lossy(&said.stderr).trim().to_owned();
        if said.exit == Some(NOT_FOUND) || says_program_missing(&stderr) {
            return anyhow!("No code-code runs on {target}, and {program} isn't on the PATH of its SSH sessions: start code-code there, or add its folder to that PATH. {stderr}");
        }
        if stderr.is_empty() {
            err
        } else {
            err.context(stderr)
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests;
