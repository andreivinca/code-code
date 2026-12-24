//! A machine another machine added, reached through that one's code-code: its
//! messages travel inside the session with it, as `Tunnel` and `Tunnelled`
//! messages, and what connects there is that machine's `ssh`, with its own keys. What
//! that `ssh` asks, a password, the user is asked here. The session at the other end
//! is one like any other, so tunnels nest.

use anyhow::{Result, anyhow};
use code_code_core::events::Question;
use code_code_remote_protocol as protocol;
use code_code_remote_protocol::TUNNEL_QUESTIONS;
use code_code_remote_protocol::codec::Codec;
use futures::{SinkExt as _, StreamExt as _};
use tokio::io::DuplexStream;
use tokio::sync::{mpsc, oneshot, watch};
use tokio_util::codec::{FramedRead, FramedWrite};

use crate::session::{Event, HANDSHAKE, Session, Tunnelled};

/// How many bytes wait in the stream between the two sessions, each way.
const BUFFER: usize = 256 * 1024;

/// A tunnel to a machine's code-code, which has heard hello.
struct Tunnel {
    /// What a session with that code-code speaks over.
    stream: DuplexStream,
    /// Why the tunnel ended, said before the stream ends.
    ended: oneshot::Receiver<String>,
    /// Whether the user is being asked something that the tunnel waits on.
    asking: watch::Receiver<bool>,
}

impl Session {
    /// The code-code of `machine`, which the code-code there added, reached through
    /// it. What `ssh` asks there on the way goes to `questions`, each answered or
    /// dropped, which declines it. It ends when its session closes, that machine is
    /// lost or this session ends; this session lasts while it is open.
    pub async fn connect_through(&self, machine: &str, questions: mpsc::UnboundedSender<Question>) -> Result<(Session, mpsc::UnboundedReceiver<Event>)> {
        let Tunnel { stream, mut ended, asking } = self.open_tunnel(machine, questions).await?;
        let (input, output) = tokio::io::split(stream);
        match Session::greeted(input, output, self.computer(), out_of_patience(asking)).await {
            Ok(connected) => Ok(connected),
            Err(err) => {
                let why = ended.try_recv().map_or(err, |why| anyhow!(why));
                Err(match self.welcome().peer.ensure(TUNNEL_QUESTIONS, "ask here for the password of a machine it reaches") {
                    Ok(()) => why,
                    Err(old) => anyhow!("{why:#}; {old}"),
                })
            }
        }
    }

    /// A tunnel to the code-code of `machine`, what `ssh` asks for it going to `questions`.
    async fn open_tunnel(&self, machine: &str, questions: mpsc::UnboundedSender<Question>) -> Result<Tunnel> {
        let (claim, mut heard) = self.open_tunnel_route(machine.to_owned(), protocol::hello(self.computer())).await?;
        let tunnel = claim.tunnel();
        let (theirs, ours) = tokio::io::duplex(BUFFER);
        let (from_session, to_session) = tokio::io::split(ours);
        let mut said = FramedRead::new(from_session, Codec::default());
        let through = self.clone();
        tokio::spawn(async move {
            while let Some(Ok(message)) = said.next().await {
                if through.send(protocol::tunnel(claim.tunnel(), message)).await.is_err() {
                    break;
                }
            }
        });
        let (ending, ended) = oneshot::channel();
        let (asked, asking) = watch::channel(false);
        let mut to_say = FramedWrite::new(to_session, Codec::default());
        let (through, title) = (self.clone(), format!("ssh {machine}"));
        tokio::spawn(async move {
            while let Some(tunnelled) = heard.recv().await {
                match tunnelled {
                    Tunnelled::Message(message) => {
                        if to_say.send(message).await.is_err() {
                            return;
                        }
                    }
                    Tunnelled::Asks { prompt, secret } => {
                        let (question, answered) = Question::new(title.clone(), prompt, secret);
                        asked.send_replace(true);
                        let _ = questions.send(question);
                        let (through, asked) = (through.clone(), asked.clone());
                        tokio::spawn(async move {
                            let answer = answered.recv().await.ok().flatten();
                            let _ = through.send(protocol::answer_tunnel(tunnel, answer)).await;
                            asked.send_replace(false);
                        });
                    }
                    Tunnelled::Ended(why) => {
                        let _ = ending.send(why);
                        break;
                    }
                }
            }
            let _ = to_say.close().await;
        });
        Ok(Tunnel { stream: theirs, ended, asking })
    }
}

/// Ends once code-code there had [`HANDSHAKE`] to say its welcome, counted again from
/// each answer of the user's to what `asking` says they are asked.
async fn out_of_patience(mut asking: watch::Receiver<bool>) {
    while let Ok(asked) = tokio::time::timeout(HANDSHAKE, reaches(&mut asking, true)).await {
        if !asked || !reaches(&mut asking, false).await {
            return std::future::pending().await;
        }
    }
}

/// Wait until `asking` is `expected`; `false` when the tunnel ended first, which ends
/// the session too.
async fn reaches(asking: &mut watch::Receiver<bool>, expected: bool) -> bool {
    asking.wait_for(|asking| *asking == expected).await.is_ok()
}
