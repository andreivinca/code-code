//! How busy another machine is, as it measures itself and its row in the lists shows.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// Above how many percent a part of a machine is nearly used up.
const HIGH: u8 = 85;

/// How long a refresh shows at least: a machine answers sooner than a person sees.
const REFRESH_SHOWS_FOR: Duration = Duration::from_millis(800);

/// How busy a machine is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineLoad {
    /// How much of all its processors was used since it measured before.
    pub cpu_percent: u8,
    pub memory: Usage,
    /// The disk its home folder is on; `None` when it cannot tell which that is.
    pub disk: Option<Usage>,
}

/// How much of something is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub used_bytes: u64,
    pub total_bytes: u64,
}

/// A part of a machine, as a bar shows how much of it is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadBar {
    /// What people call the part.
    pub name: &'static str,
    pub percent: u8,
    /// How much that is; `None` for the processors, which have no size.
    pub usage: Option<Usage>,
}

/// The user asked a machine to measure itself again.
#[derive(Clone, Copy, Debug)]
pub struct LoadRefresh {
    asked: Instant,
    answered: bool,
}

impl LoadRefresh {
    /// The user asks now.
    pub fn start() -> Self {
        Self { asked: Instant::now(), answered: false }
    }

    /// The machine answered, or will not; how long the refresh goes on showing.
    pub fn answer(&mut self) -> Duration {
        self.answered = true;
        REFRESH_SHOWS_FOR.saturating_sub(self.asked.elapsed())
    }

    /// Whether the user is to see that it is under way.
    pub fn is_shown(&self) -> bool {
        !self.answered || self.asked.elapsed() < REFRESH_SHOWS_FOR
    }
}

impl MachineLoad {
    /// A bar for each part measured: the processors, the memory, then the disk.
    pub fn bars(&self) -> impl Iterator<Item = LoadBar> {
        let sized = |name, usage: Usage| LoadBar { name, percent: usage.percent(), usage: Some(usage) };
        let cpu = LoadBar { name: "CPU", percent: self.cpu_percent, usage: None };
        [cpu, sized("RAM", self.memory)].into_iter().chain(self.disk.map(|disk| sized("Disk", disk)))
    }

    /// It in words, for people (`CPU 34%  ·  RAM 38%  ·  Disk 82%`).
    pub fn describe(&self) -> String {
        self.bars().map(|bar| format!("{} {}%", bar.name, bar.percent)).collect::<Vec<_>>().join("  ·  ")
    }
}

impl Usage {
    pub fn percent(&self) -> u8 {
        let used = u128::from(self.used_bytes.min(self.total_bytes)) * 100;
        used.checked_div(u128::from(self.total_bytes)).and_then(|percent| u8::try_from(percent).ok()).unwrap_or_default()
    }

    /// It in words, for people (`12.4 GB of 32 GB`).
    pub fn describe(&self) -> String {
        format!("{} of {}", size(self.used_bytes), size(self.total_bytes))
    }
}

/// `bytes` in gigabytes, or in terabytes from one up, to a decimal unless that is zero.
fn size(bytes: u64) -> String {
    let gigabytes = bytes as f64 / f64::from(1 << 30);
    let (amount, unit) = match gigabytes >= 1024. {
        true => (gigabytes / 1024., "TB"),
        false => (gigabytes, "GB"),
    };
    format!("{} {unit}", (amount * 10.).round() / 10.)
}

impl LoadBar {
    /// Whether so much is used that the user should notice.
    pub fn is_high(self) -> bool {
        self.percent > HIGH
    }
}

#[cfg(test)]
mod tests {
    use super::{LoadBar, LoadRefresh, MachineLoad, Usage};

    fn gigabytes(used: u64, total: u64) -> Usage {
        Usage { used_bytes: used << 30, total_bytes: total << 30 }
    }

    #[test]
    fn a_load_has_a_bar_for_each_part_measured_high_when_nearly_used_up() {
        let load = MachineLoad { cpu_percent: 34, memory: gigabytes(8, 32), disk: Some(gigabytes(430, 500)) };
        let bars: Vec<_> = load.bars().map(|bar| (bar.percent, bar.is_high())).collect();
        assert_eq!(bars, [(34, false), (25, false), (86, true)]);
        assert_eq!(load.describe(), "CPU 34%  ·  RAM 25%  ·  Disk 86%");
        assert!(!LoadBar { name: "CPU", percent: 85, usage: None }.is_high());
        let diskless = MachineLoad { disk: None, ..load };
        assert_eq!(diskless.bars().count(), 2);
        assert_eq!(diskless.describe(), "CPU 34%  ·  RAM 25%");
    }

    #[test]
    fn a_refresh_shows_until_answered_and_long_enough_to_be_seen() {
        let mut refresh = LoadRefresh::start();
        let left = refresh.answer();
        assert!(!left.is_zero() && refresh.is_shown());
        std::thread::sleep(left);
        assert!(!refresh.is_shown());
        assert!(LoadRefresh { answered: false, ..refresh }.is_shown());
    }

    #[test]
    fn what_is_used_is_said_in_gigabytes_or_terabytes() {
        assert_eq!(gigabytes(8, 32).describe(), "8 GB of 32 GB");
        assert_eq!(Usage { used_bytes: 12_700 << 20, total_bytes: 1536 << 30 }.describe(), "12.4 GB of 1.5 TB");
    }

    #[test]
    fn what_has_no_size_is_not_used() {
        assert_eq!(gigabytes(0, 0).percent(), 0);
        assert_eq!(gigabytes(3, 2).percent(), 100);
    }
}
