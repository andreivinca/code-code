//! Process helpers: running a tool quietly, and ending a process together with
//! everything it started.

use std::ffi::OsStr;
use std::process::{Command, Stdio};

use anyhow::{Context as _, bail};

/// Windows process creation flag that keeps a console window from flashing up.
#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Windows process creation flag for a process that outlives the console of the one starting it.
#[cfg(windows)]
pub const DETACHED_PROCESS: u32 = 0x0000_0008;

/// `program`, to run without input and without a console window.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    command.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// What `command` printed to stdout; when it fails, what it printed to stderr is the error.
pub fn output_of(mut command: Command) -> anyhow::Result<String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let output = command.stdout(Stdio::piped()).stderr(Stdio::piped()).output().with_context(|| format!("Could not run {program}"))?;
    if !output.status.success() {
        bail!("{program} failed: {}", String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Kill a process and all of its children (`dotnet run` starts the app as a child).
pub fn kill_tree(pid: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(unix)]
    {
        // `dotnet run` starts the app as a grandchild, so walk the whole tree; ask
        // politely first, then force whatever is still alive (like `taskkill /F`).
        let pids = descendants(pid);
        let signal = move |sig: &str| {
            let _ = Command::new("kill").arg(sig).args(&pids).stdout(Stdio::null()).stderr(Stdio::null()).status();
        };
        signal("-TERM");
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(2));
            signal("-KILL");
        });
    }
}

/// `pid` and every process below it, as strings ready for `kill`.
#[cfg(unix)]
fn descendants(pid: u32) -> Vec<String> {
    let table = Command::new("ps")
        .args(["-A", "-o", "pid=,ppid="])
        .stderr(Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let pairs: Vec<(u32, u32)> = table
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace().map(|n| n.parse().ok());
            Some((it.next()??, it.next()??))
        })
        .collect();
    let mut out = vec![pid];
    let mut i = 0;
    while i < out.len() {
        let parent = out[i];
        out.extend(pairs.iter().filter(|(_, pp)| *pp == parent).map(|(p, _)| *p));
        i += 1;
    }
    out.iter().map(u32::to_string).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn kill_tree_reaches_grandchildren() {
        // A process two levels down, like an app started from a terminal's shell.
        let mut parent = Command::new("sh").args(["-c", r#"sh -c 'sleep 60 & echo $!; wait'; :"#]).stdout(Stdio::piped()).spawn().unwrap();
        let mut line = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(parent.stdout.take().unwrap()), &mut line).unwrap();
        let grandchild = line.trim().to_string();
        kill_tree(parent.id());
        parent.wait().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        let alive = Command::new("kill").args(["-0", &grandchild]).stderr(Stdio::null()).status().unwrap().success();
        assert!(!alive, "grandchild {grandchild} survived");
    }
}
