//! How busy this machine is, measured for a client for as long as it watches, or once.

use std::path::PathBuf;
use std::time::Duration;

use code_code_core::paths;
use code_code_core::plugin::remote::{MachineLoad, Usage};
use code_code_core::runtime::{self, Task};
use code_code_remote_protocol::{self as protocol, ServerMessage};
use serde_json::Value;
use smol::channel::Sender;
use sysinfo::{Disks, Error, MINIMUM_CPU_UPDATE_INTERVAL, System};

/// The time between two measures.
const EVERY: Duration = Duration::from_secs(30);

/// How busy this machine is now; `None` for a system that can't be measured.
pub(crate) async fn measure_once() -> Option<MachineLoad> {
    let mut meter = runtime::background(Meter::start).await.ok()?;
    runtime::sleep(MINIMUM_CPU_UPDATE_INTERVAL).await;
    Some(runtime::background(move || meter.measure()).await)
}

/// Say to `out` how busy this machine is, soon and then [`EVERY`] so often, until the task
/// is dropped or nobody hears it. Of a system that can't be measured nothing is said.
pub(super) fn watch(out: Sender<Value>) -> Task<()> {
    runtime::spawn(async move {
        let Ok(mut meter) = runtime::background(Meter::start).await else {
            return;
        };
        runtime::sleep(MINIMUM_CPU_UPDATE_INTERVAL).await;
        loop {
            let load;
            (meter, load) = runtime::background(move || {
                let load = meter.measure();
                (meter, load)
            })
            .await;
            let Ok(message) = protocol::encode(&ServerMessage::Load(load)) else {
                break;
            };
            if out.try_send(message).is_err() {
                break;
            }
            runtime::sleep(EVERY).await;
        }
    })
}

/// What measures this machine: the use of its processors is counted between two measures.
struct Meter {
    system: System,
    disks: Disks,
    home: Option<PathBuf>,
}

impl Meter {
    fn start() -> Result<Self, Error> {
        let mut system = System::new()?;
        system.refresh_cpu_usage();
        Ok(Self { system, disks: Disks::new()?, home: dirs::home_dir().and_then(|home| paths::canonical(&home)) })
    }

    fn measure(&mut self) -> MachineLoad {
        self.system.refresh_cpu_usage();
        self.system.refresh_memory();
        MachineLoad {
            cpu_percent: self.system.global_cpu_usage().round().clamp(0., 100.) as u8,
            memory: Usage { used_bytes: self.system.used_memory(), total_bytes: self.system.total_memory() },
            disk: self.home_disk(),
        }
    }

    /// How full the disk of the home folder is: the one mounted nearest above it.
    fn home_disk(&mut self) -> Option<Usage> {
        self.disks.refresh(true);
        let home = self.home.as_ref()?;
        let disk = self.disks.iter().filter(|disk| home.starts_with(disk.mount_point())).max_by_key(|disk| disk.mount_point().components().count())?;
        let total_bytes = disk.total_space();
        Some(Usage { used_bytes: total_bytes.saturating_sub(disk.available_space()), total_bytes })
    }
}
