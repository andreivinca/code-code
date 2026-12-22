//! Passwords for ssh, typed in the window. `ssh` runs code-code itself as its
//! askpass helper (`SSH_ASKPASS`), as VS Code's Remote-SSH does; the helper hands
//! ssh's prompt to the code-code that started ssh, which asks the user, in its own
//! window or, for a machine a client reaches through this one, on the client's
//! side, and sends the answer back for the helper to print.
//!
//! A password that let ssh in is kept, in memory only, for the other `ssh`
//! processes to the same machine (connecting takes a few, the ports of pages it
//! opens one each, and each client that reaches it through here), so they do not ask
//! again. It is forgotten once ssh does not get in with it.
//!
//! A question the user declined ends the asking: the `ssh` processes of the
//! connection get no answer from then on, and fail.

use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use code_code_core::events::Question;
use code_code_core::runtime;
use code_code_remote_protocol::endpoint::new_token;
use serde::{Deserialize, Serialize};
use smol::channel::{Sender, bounded, unbounded};

/// Set for the askpass helper: the port and token of the code-code that asks.
const ASKPASS_ENV: &str = "CODE_CODE_ASKPASS";

/// What the helper sends: ssh's prompt.
#[derive(Serialize, Deserialize)]
struct Prompt {
    token: String,
    prompt: String,
}

/// What the helper gets back; `None` when the user declined.
#[derive(Serialize, Deserialize)]
struct Answer {
    answer: Option<String>,
}

/// A prompt on its way to the engine's thread, with where its answer goes.
struct Asked {
    prompt: String,
    answer: Sender<Option<String>>,
}

/// Answers to ssh's prompts by prompt.
type Answers = Arc<Mutex<HashMap<String, String>>>;

/// Where the askpass helpers of the `ssh` processes to one machine reach this engine.
pub(crate) struct Askpass {
    port: u16,
    token: String,
    /// The passwords that let ssh in, and those typed since, until ssh gets in.
    passwords: Passwords,
    /// Whether the user declined a question; none is asked from then on.
    declined: Rc<Cell<bool>>,
    /// Tells the listening thread to stop.
    closed: Arc<AtomicBool>,
}

/// The passwords ssh got into one machine with, which every connection to it shares.
#[derive(Clone, Default)]
pub(crate) struct KnownPasswords(Answers);

/// The passwords one connection gives ssh; any thread can say whether ssh got in with them.
#[derive(Clone)]
pub(crate) struct Passwords {
    /// Typed since ssh last got in.
    tried: Answers,
    /// Those ssh got in with.
    known: KnownPasswords,
    /// Whether ssh was given one of `known` since it last got in.
    reused: Arc<AtomicBool>,
}

impl Passwords {
    fn new(known: KnownPasswords) -> Self {
        Self { tried: Answers::default(), known, reused: Arc::default() }
    }

    /// The password ssh got in with before when it asked `prompt`, given to it again.
    fn reuse(&self, prompt: &str) -> Option<String> {
        let password = lock(&self.known.0).get(prompt).cloned()?;
        self.reused.store(true, Ordering::Relaxed);
        Some(password)
    }

    /// ssh got in: the passwords typed for it were right.
    pub(crate) fn accepted(&self) {
        let tried = std::mem::take(&mut *lock(&self.tried));
        lock(&self.known.0).extend(tried);
        self.reused.store(false, Ordering::Relaxed);
    }

    /// ssh did not get in: the passwords it was given, typed or known, are not right,
    /// and the next connection asks for them.
    pub(crate) fn refused(&self) {
        lock(&self.tried).clear();
        if self.reused.swap(false, Ordering::Relaxed) {
            lock(&self.known.0).clear();
        }
    }
}

fn lock(answers: &Answers) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
    answers.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Askpass {
    /// Take the prompts of the `ssh` processes to `machine`, putting those that `known`
    /// does not answer to the user with `put`.
    pub(crate) fn start(machine: &str, known: KnownPasswords, put: impl Fn(Question) + 'static) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        let (token, closed) = (new_token(), Arc::new(AtomicBool::new(false)));
        let (to_engine, asked) = unbounded::<Asked>();
        let (expected, stop) = (token.clone(), closed.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                if let Ok(stream) = stream {
                    let (expected, to_engine) = (expected.clone(), to_engine.clone());
                    std::thread::spawn(move || serve_helper(stream, &expected, &to_engine));
                }
            }
        });
        let (passwords, declined) = (Passwords::new(known), Rc::new(Cell::new(false)));
        let (title, typed, refused) = (format!("ssh {machine}"), passwords.clone(), declined.clone());
        runtime::spawn(async move {
            while let Ok(Asked { prompt, answer }) = asked.recv().await {
                if refused.get() {
                    let _ = answer.try_send(None);
                    continue;
                }
                let secret = is_secret(&prompt);
                if secret && let Some(password) = typed.reuse(&prompt) {
                    let _ = answer.try_send(Some(password));
                    continue;
                }
                let (question, answered) = Question::new(title.clone(), prompt.clone(), secret);
                put(question);
                let given = answered.recv().await.ok().flatten();
                if given.is_none() {
                    refused.set(true);
                }
                if let (true, Some(password)) = (secret, &given) {
                    lock(&typed.tried).insert(prompt, password.clone());
                }
                let _ = answer.try_send(given);
            }
        })
        .detach();
        Ok(Self { port, token, passwords, declined, closed })
    }

    /// What the helper is given to reach this: the port and the token.
    fn handle(&self) -> String {
        format!("{} {}", self.port, self.token)
    }

    /// What `ssh` is run with to ask its questions here.
    pub(crate) fn env(&self) -> Vec<(OsString, OsString)> {
        let Ok(exe) = std::env::current_exe() else {
            return Vec::new();
        };
        vec![
            ("SSH_ASKPASS".into(), exe.into_os_string()),
            ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
            (ASKPASS_ENV.into(), self.handle().into()),
        ]
    }

    /// The passwords typed for the machine.
    pub(crate) fn passwords(&self) -> Passwords {
        self.passwords.clone()
    }

    /// Whether the user declined a question, so that ssh got no answer.
    pub(crate) fn declined(&self) -> bool {
        self.declined.get()
    }
}

impl Drop for Askpass {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
    }
}

/// Answer one helper: pass its prompt on, then send it the answer.
fn serve_helper(stream: TcpStream, token: &str, to_engine: &Sender<Asked>) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut line = String::new();
    if BufReader::new(stream).read_line(&mut line).is_err() {
        return;
    }
    let Ok(Prompt { token: given, prompt }) = serde_json::from_str(&line) else {
        return;
    };
    if given != token {
        return;
    }
    let (answer, answered) = bounded(1);
    if to_engine.send_blocking(Asked { prompt, answer }).is_err() {
        return;
    }
    let answer = Answer { answer: answered.recv_blocking().ok().flatten() };
    if let Ok(text) = serde_json::to_string(&answer) {
        let _ = writeln!(writer, "{text}");
    }
}

/// Whether ssh asks for a secret (a password, a passphrase) rather than a yes or no
/// (whether to trust the machine's key).
fn is_secret(prompt: &str) -> bool {
    !prompt.contains("(yes/no")
}

/// Whether this process is ssh's askpass helper.
pub fn askpass_requested() -> bool {
    std::env::var_os(ASKPASS_ENV).is_some()
}

/// Be ssh's askpass helper: ask the code-code that started ssh `prompt`, and print
/// the answer for ssh. The exit code is what ssh expects: 0 with an answer, 1 when
/// the user declined or nobody could be asked.
pub fn askpass(prompt: &str) -> i32 {
    let asked = std::env::var(ASKPASS_ENV).map_err(anyhow::Error::from).and_then(|handle| ask(&handle, prompt));
    match asked {
        Ok(Some(answer)) => {
            println!("{answer}");
            0
        }
        Ok(None) => 1,
        Err(error) => {
            eprintln!("code-code could not ask for the password: {error:#}");
            1
        }
    }
}

/// Ask the code-code at `handle` (its port and token) `prompt`.
fn ask(handle: &str, prompt: &str) -> anyhow::Result<Option<String>> {
    let (port, token) = handle.split_once(' ').ok_or_else(|| anyhow::anyhow!("{ASKPASS_ENV} is not a port and a token"))?;
    let mut stream = TcpStream::connect(("127.0.0.1", port.parse::<u16>()?))?;
    let request = Prompt { token: token.to_string(), prompt: prompt.to_string() };
    writeln!(stream, "{}", serde_json::to_string(&request)?)?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line)?;
    let Answer { answer } = serde_json::from_str(&line)?;
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use code_code_core::events::Question;
    use code_code_core::runtime;
    use smol::channel::{Receiver, unbounded};

    use super::{Askpass, KnownPasswords, ask, is_secret};

    /// Where ssh to `me@machine` asks, knowing `known`, and the questions put to the user.
    fn asking(known: &KnownPasswords) -> (Askpass, Receiver<Question>) {
        let (put, asked) = unbounded();
        let askpass = Askpass::start("me@machine", known.clone(), move |question| {
            let _ = put.try_send(question);
        });
        (askpass.unwrap(), asked)
    }

    /// What ssh is answered when it asks `askpass` for the password.
    async fn password(askpass: &Askpass) -> Option<String> {
        let handle = askpass.handle();
        runtime::background(move || ask(&handle, "me@machine's password: ").unwrap()).await
    }

    #[test]
    fn the_user_answers_the_helper_and_a_right_password_is_not_asked_again() {
        runtime::block_on(async {
            let (askpass, asked) = asking(&KnownPasswords::default());
            let handle = askpass.handle();
            let helper = runtime::background({
                let handle = handle.clone();
                move || ask(&handle, "me@machine's password: ").unwrap()
            });
            let question = asked.recv().await.unwrap();
            assert_eq!((question.title.as_str(), question.secret), ("ssh me@machine", true));
            question.answer(Some("hunter2".into()));
            assert_eq!(helper.await.as_deref(), Some("hunter2"));

            askpass.passwords().accepted();
            let again = runtime::background(move || ask(&handle, "me@machine's password: ").unwrap());
            assert_eq!(again.await.as_deref(), Some("hunter2"));
            assert!(asked.try_recv().is_err());
        });
    }

    /// A password typed for one connection lets the next ones in, until it no longer does.
    #[test]
    fn a_known_password_is_shared_until_ssh_does_not_get_in_with_it() {
        runtime::block_on(async {
            let known = KnownPasswords::default();
            let (first, asked) = asking(&known);
            let answering = async { asked.recv().await.unwrap().answer(Some("hunter2".into())) };
            let (given, ()) = smol::future::zip(password(&first), answering).await;
            assert_eq!(given.as_deref(), Some("hunter2"));
            first.passwords().accepted();
            drop(first);

            let (second, asked) = asking(&known);
            assert_eq!(password(&second).await.as_deref(), Some("hunter2"));
            assert!(asked.try_recv().is_err());
            second.passwords().refused();
            let answering = async { asked.recv().await.unwrap().answer(Some("changed".into())) };
            let (given, ()) = smol::future::zip(password(&second), answering).await;
            assert_eq!(given.as_deref(), Some("changed"));
        });
    }

    #[test]
    fn once_the_user_declines_nothing_more_is_asked() {
        runtime::block_on(async {
            let (askpass, asked) = asking(&KnownPasswords::default());
            let handle = askpass.handle();
            let helper = runtime::background({
                let handle = handle.clone();
                move || ask(&handle, "me@machine's password: ").unwrap()
            });
            let question = asked.recv().await.unwrap();
            question.answer(None);
            assert_eq!(helper.await, None);
            assert!(askpass.declined());

            let again = runtime::background(move || ask(&handle, "me@machine's password: ").unwrap());
            assert_eq!(again.await, None);
            assert!(asked.try_recv().is_err());
        });
    }

    #[test]
    fn a_wrong_token_gets_no_answer() {
        runtime::block_on(async {
            let (askpass, _asked) = asking(&KnownPasswords::default());
            let handle = format!("{} not-the-token", askpass.port);
            assert!(runtime::background(move || ask(&handle, "password: ")).await.is_err());
        });
    }

    #[test]
    fn passwords_are_secret_and_host_keys_are_not() {
        assert!(is_secret("me@machine's password: "));
        assert!(is_secret("Enter passphrase for key '/home/me/.ssh/id_ed25519': "));
        assert!(!is_secret("Are you sure you want to continue connecting (yes/no/[fingerprint])? "));
    }
}
