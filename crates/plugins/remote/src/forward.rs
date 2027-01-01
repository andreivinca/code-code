//! Ports of another machine brought here with `ssh -L`, so that a page an app there
//! serves to its own machine opens here as it would there.

use std::cell::RefCell;
use std::collections::HashMap;
use std::net::TcpStream;
use std::process::{Child, Stdio};
use std::time::Duration;

use crate::connect::{self, Ssh};

/// How long a forwarded port gets to open before the page opens anyway.
const FORWARD_TIMEOUT: Duration = Duration::from_secs(10);

/// The `ssh` processes that bring ports of the other machine here, by port. They end
/// with this.
#[derive(Default)]
pub(crate) struct Forwards {
    children: RefCell<HashMap<u16, Child>>,
}

impl Forwards {
    /// Bring `port` of `ssh`'s machine here, unless it is here already.
    pub(crate) fn open(&self, ssh: &Ssh, port: u16) -> std::io::Result<()> {
        if self.children.borrow().contains_key(&port) {
            return Ok(());
        }
        let child = forward_port(ssh, port)?;
        self.children.borrow_mut().insert(port, child);
        Ok(())
    }

    /// Bring no port here any more.
    pub(crate) fn end(&self) {
        for (_, mut child) in self.children.borrow_mut().drain() {
            connect::end(&mut child);
        }
    }
}

impl Drop for Forwards {
    fn drop(&mut self) {
        self.end();
    }
}

/// The port of a page the other machine serves to itself (`http://localhost:5000`).
pub(crate) fn local_port(url: &str) -> Option<u16> {
    let url = url::Url::parse(url).ok()?;
    let local = matches!(url.host_str()?, "localhost" | "127.0.0.1" | "[::1]");
    local.then(|| url.port_or_known_default()).flatten()
}

/// `ssh -L`: the other machine's `port` on this one's.
fn forward_port(ssh: &Ssh, port: u16) -> std::io::Result<Child> {
    let forward = format!("{port}:localhost:{port}");
    ssh.command()
        .args(["-N", "-o", "ExitOnForwardFailure=yes", "-L", &forward, ssh.machine()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
}

/// Wait (a while) until something takes connections on `port` here.
pub(crate) fn wait_for_port(port: u16) {
    let started = std::time::Instant::now();
    while started.elapsed() < FORWARD_TIMEOUT {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[cfg(test)]
mod tests {
    use super::local_port;

    #[test]
    fn pages_of_the_machine_itself_have_their_port_forwarded() {
        assert_eq!(local_port("http://localhost:5000/swagger"), Some(5000));
        assert_eq!(local_port("https://127.0.0.1:7001"), Some(7001));
        assert_eq!(local_port("https://example.com"), None);
    }
}
