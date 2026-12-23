//! Staying connected to the host: one task on the chat's runtime connects, passes on what
//! the host says, and connects again when that ends.

use std::sync::Arc;
use std::time::Duration;

use agent_chat_connect::Where;
use loft_client::{Client, ClientEvent};
use loft_protocol::ClientKind;
use tokio::sync::Notify;
use tokio::sync::mpsc::UnboundedSender;

use super::Store;

const BUILD: &str = env!("CARGO_PKG_VERSION");
/// How long before connecting again after a connection ended.
const AFTER_LOSS: Duration = Duration::from_millis(500);
/// How long between attempts to reach the host of this machine, which is started by them.
const BETWEEN_ATTEMPTS: Duration = Duration::from_secs(2);
/// The longest wait before trying again to reach another machine, which may be asleep.
const LONGEST_WAIT: Duration = Duration::from_secs(30);

/// Something the store is to take, on the thread it lives on.
pub struct News(pub(super) What);

pub(super) enum What {
    Connected(Client),
    /// The host cannot be reached, for this reason.
    Unreachable(String),
    /// The connection ended.
    Lost,
    FromHost(Box<ClientEvent>),
    /// An answer came; this is what to do with it.
    Then(Box<dyn FnOnce(&mut Store) + Send>),
}

/// How long to wait after `failures` failed attempts in a row.
fn wait_after(failures: u32, elsewhere: bool) -> Duration {
    match elsewhere {
        true => Duration::from_secs(1 << failures.min(5)).min(LONGEST_WAIT),
        false => BETWEEN_ATTEMPTS,
    }
}

/// Keep a connection to the host at `place` until nobody takes its `news`; `retry` ends a
/// wait between attempts.
pub(super) async fn keep(place: Where, news: UnboundedSender<News>, retry: Arc<Notify>) {
    tokio::select! {
        () = news.closed() => {}
        () = connect_again_and_again(&place, &news, &retry) => {}
    }
}

async fn connect_again_and_again(place: &Where, news: &UnboundedSender<News>, retry: &Notify) {
    let mut failures = 0;
    loop {
        let wait = match agent_chat_connect::connect(place, ClientKind::LocalUi, BUILD).await {
            Ok((client, mut events)) => {
                failures = 0;
                let _ = news.send(News(What::Connected(client)));
                while let Some(event) = events.recv().await.filter(|event| !matches!(event, ClientEvent::Disconnected)) {
                    let _ = news.send(News(What::FromHost(Box::new(event))));
                }
                let _ = news.send(News(What::Lost));
                AFTER_LOSS
            }
            Err(error) => {
                failures += 1;
                let _ = news.send(News(What::Unreachable(format!("{error:#}"))));
                wait_after(failures, place.machine().is_some())
            }
        };
        let _ = tokio::time::timeout(wait, retry.notified()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_machine_that_stays_away_is_tried_less_often() {
        let waits: Vec<u64> = (1..=7).map(|failures| wait_after(failures, true).as_secs()).collect();
        assert_eq!(waits, [2, 4, 8, 16, 30, 30, 30]);
        assert_eq!(wait_after(7, false), BETWEEN_ATTEMPTS);
    }
}
