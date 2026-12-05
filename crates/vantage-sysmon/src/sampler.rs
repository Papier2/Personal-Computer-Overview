//! Background sampling. Runs on its own OS thread so slow `/proc` scans never
//! stall the UI. Each tick builds a self-contained [`Snapshot`].

use std::thread;
use std::time::{Duration, Instant};

use sysinfo::{
    Components, CpuRefreshKind, Disks, Gpus, MemoryRefreshKind, Networks, ProcessRefreshKind,
    ProcessesToUpdate, RefreshKind, System,
};

/// User-tunable sampler settings (`[modules.sysmon]` in config.toml).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SysmonSettings {
    /// Sample period in ms. 1000 is btop's default; lower costs more CPU.
    pub interval_ms: u64,
    /// How many processes to keep (sorted by CPU).
    pub max_processes: usize,
}

impl Default for SysmonSettings {
    fn default() -> Self {
        Self { interval_ms: 1000, max_processes: 60 }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub cpu: CpuSnap,
    pub mem: MemSnap,
    pub gpus: Vec<GpuSnap>,
    pub disks: Vec<DiskSnap>,
    pub disk_read_bps: f64,
    pub disk_write_bps: f64,
    pub net: NetSnap,
    pub processes: Vec<ProcSnap>,
    pub process_count: usize,
    pub system: SystemInfo,
}

#[derive(Debug, Clone, Default)]
pub struct CpuSnap {
    /// 0..=100
    pub total: f32,
    /// 0..=100 per logical core
    pub per_core: Vec<f32>,
    pub avg_freq_mhz: u64,
    pub max_freq_mhz: u64,
    pub temp_c: Option<f32>,
    pub load_avg: [f64; 3],
}

#[derive(Debug, Clone, Default)]
pub struct MemSnap {
    pub total: u64,
    pub used: u64,
    pub available: u64,
    pub swap_total: u64,
    pub swap_used: u64,
}

#[derive(Debug, Clone, Default)]
pub struct GpuSnap {
    pub name: String,
    pub vendor: String,
    /// 0..=100, `None` when the driver doesn't expose it to normal users.
    pub usage: Option<f32>,
    pub mem_used: Option<u64>,
    pub mem_total: Option<u64>,
    pub temp_c: Option<f32>,
}

#[derive(Debug, Clone, Default)]
pub struct DiskSnap {
    pub name: String,
    pub mount: String,
    pub fs: String,
    pub total: u64,
    pub available: u64,
    pub removable: bool,
}

#[derive(Debug, Clone, Default)]
pub struct NetSnap {
    pub rx_bps: f64,
    pub tx_bps: f64,
    pub total_rx: u64,
    pub total_tx: u64,
    /// (interface, rx_bps, tx_bps), busiest first, loopback excluded.
    pub interfaces: Vec<(String, f64, f64)>,
}

#[derive(Debug, Clone, Default)]
pub struct ProcSnap {
    pub pid: u32,
    pub name: String,
    /// Percent of the whole machine (0..=100), not of one core.
    pub cpu: f32,
    pub mem: u64,
}

#[derive(Debug, Clone, Default)]
pub struct SystemInfo {
    pub hostname: String,
    pub os: String,
    pub kernel: String,
    pub cpu_brand: String,
    pub logical_cores: usize,
    pub physical_cores: Option<usize>,
    pub uptime: Duration,
}

/// Spawns the sampler thread. Snapshots arrive on the returned channel; the
/// thread exits when the receiver is dropped.
pub fn spawn(settings: SysmonSettings) -> flume::Receiver<Snapshot> {
    let (tx, rx) = flume::bounded(2);
    thread::Builder::new()
        .name("vantage-sysmon".into())
        .spawn(move || run(settings, tx))
        .expect("spawn sysmon thread");
    rx
}

fn run(settings: SysmonSettings, tx: flume::Sender<Snapshot>) {
    let interval = Duration::from_millis(settings.interval_ms.clamp(250, 10_000));
    let mut sys = match System::new_with_specifics(
        RefreshKind::nothing()
            .with_cpu(CpuRefreshKind::everything())
            .with_memory(MemoryRefreshKind::everything()),
    ) {
        Ok(s) => s,
        Err(e) => {
            log::error!("sysmon: cannot read system info: {e}");
            return;
        }
    };
    let mut networks = Networks::new_with_refreshed_list().ok();
    let mut disks = Disks::new_with_refreshed_list().ok();
    let mut components = Components::new_with_refreshed_list().ok();
    let mut gpus = Gpus::new_with_refreshed_list().ok();

    let mut info = SystemInfo {
        hostname: System::host_name().unwrap_or_default(),
        os: System::long_os_version().unwrap_or_default(),
        kernel: System::kernel_version().unwrap_or_default(),
        cpu_brand: sys.cpus().first().map(|c| c.brand().trim().to_string()).unwrap_or_default(),
        logical_cores: sys.cpus().len(),
        physical_cores: System::physical_core_count().ok(),
        uptime: Duration::ZERO,
    };
    let cores = info.logical_cores.max(1) as f32;

    // CPU usage needs two samples; prime it.
    thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
    let mut last = Instant::now();

    loop {
        sys.refresh_cpu_specifics(CpuRefreshKind::everything());
        sys.refresh_memory();
        sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_cpu().with_memory(),
        );
        let elapsed = last.elapsed().as_secs_f64().max(0.001);
        last = Instant::now();

        let mut snap = Snapshot::default();

        // CPU
        let cpus = sys.cpus();
        snap.cpu.total = sys.global_cpu_usage();
        snap.cpu.per_core = cpus.iter().map(|c| c.usage()).collect();
        let freqs: Vec<u64> = cpus.iter().map(|c| c.frequency()).filter(|f| *f > 0).collect();
        snap.cpu.avg_freq_mhz =
            if freqs.is_empty() { 0 } else { freqs.iter().sum::<u64>() / freqs.len() as u64 };
        snap.cpu.max_freq_mhz = freqs.iter().copied().max().unwrap_or(0);
        if let Ok(l) = System::load_average() {
            snap.cpu.load_avg = [l.one, l.five, l.fifteen];
        }

        // Temperatures (hwmon). Labels vary by driver.
        if let Some(c) = components.as_mut() {
            c.refresh(false);
            snap.cpu.temp_c = pick_temp(c, &["tctl", "tdie", "package id 0", "cpu"]);
        }

        // Memory
        snap.mem = MemSnap {
            total: sys.total_memory(),
            used: sys.used_memory(),
            available: sys.available_memory(),
            swap_total: sys.total_swap(),
            swap_used: sys.used_swap(),
        };

        // GPUs (amdgpu sysfs / NVML / Vulkan, via sysinfo)
        if let Some(g) = gpus.as_mut() {
            g.refresh(true);
            let gpu_temp = components
                .as_ref()
                .and_then(|c| pick_temp(c, &["amdgpu", "nvidia", "nouveau", "i915", "xe "]));
            snap.gpus = g
                .iter()
                .map(|gpu| GpuSnap {
                    name: gpu.model().unwrap_or("GPU").to_string(),
                    vendor: gpu.vendor().unwrap_or("").to_string(),
                    usage: gpu.usage(),
                    mem_used: gpu.used_memory(),
                    mem_total: gpu.total_memory(),
                    temp_c: gpu_temp,
                })
                .collect();
        }

        // Disks: space + IO rate.
        if let Some(d) = disks.as_mut() {
            d.refresh(true);
            let (mut r, mut w) = (0u64, 0u64);
            let mut seen = std::collections::HashSet::new();
            for disk in d.iter() {
                let u = disk.usage();
                // Several mounts can share one device (btrfs subvolumes on Nobara).
                if seen.insert(disk.name().to_owned()) {
                    r += u.read_bytes;
                    w += u.written_bytes;
                }
            }
            snap.disk_read_bps = r as f64 / elapsed;
            snap.disk_write_bps = w as f64 / elapsed;
            let mut by_dev = std::collections::HashMap::new();
            for disk in d.iter() {
                let mount = disk.mount_point().to_string_lossy().to_string();
                if mount.starts_with("/var/lib/") || mount.starts_with("/snap") {
                    continue;
                }
                // Keep the shortest mount path per device (/ over /home on btrfs).
                let entry = by_dev.entry(disk.name().to_owned()).or_insert_with(|| DiskSnap {
                    name: disk.name().to_string_lossy().to_string(),
                    mount: mount.clone(),
                    fs: disk.file_system().to_string_lossy().to_string(),
                    total: disk.total_space(),
                    available: disk.available_space(),
                    removable: disk.is_removable(),
                });
                if mount.len() < entry.mount.len() {
                    entry.mount = mount;
                }
            }
            snap.disks = by_dev.into_values().collect();
            snap.disks.sort_by(|a, b| a.mount.cmp(&b.mount));
        }

        // Network
        if let Some(n) = networks.as_mut() {
            n.refresh(true);
            for (name, data) in n.iter() {
                let name = name.to_string_lossy().to_string();
                if name == "lo" {
                    continue;
                }
                let rx = data.received() as f64 / elapsed;
                let tx = data.transmitted() as f64 / elapsed;
                snap.net.rx_bps += rx;
                snap.net.tx_bps += tx;
                snap.net.total_rx += data.total_received();
                snap.net.total_tx += data.total_transmitted();
                snap.net.interfaces.push((name, rx, tx));
            }
            snap.net.interfaces.sort_by(|a, b| (b.1 + b.2).total_cmp(&(a.1 + a.2)).then(a.0.cmp(&b.0)));
        }

        // Processes
        let procs = sys.processes();
        snap.process_count = procs.len();
        let mut list: Vec<ProcSnap> = procs
            .values()
            .filter(|p| p.thread_kind().is_none())
            .map(|p| ProcSnap {
                pid: p.pid().as_u32(),
                name: p.name().to_string_lossy().to_string(),
                cpu: p.cpu_usage() / cores,
                mem: p.memory(),
            })
            .collect();
        list.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(b.mem.cmp(&a.mem)));
        list.truncate(settings.max_processes);
        snap.processes = list;

        info.uptime = Duration::from_secs(System::uptime().unwrap_or(0));
        snap.system = info.clone();

        if tx.send(snap).is_err() {
            return; // UI gone
        }
        thread::sleep(interval.saturating_sub(last.elapsed()));
    }
}

fn pick_temp(components: &Components, needles: &[&str]) -> Option<f32> {
    for needle in needles {
        if let Some(t) = components
            .iter()
            .filter(|c| c.label().to_lowercase().contains(needle))
            .filter_map(|c| c.temperature())
            .find(|t| t.is_finite() && *t > 0.0)
        {
            return Some(t);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs against the real machine: proves the sampler produces sane data
    /// without root. CI containers have /proc, so this is portable.
    #[test]
    fn produces_snapshots() {
        let rx = spawn(SysmonSettings { interval_ms: 250, max_processes: 10 });
        let snap = rx.recv_timeout(Duration::from_secs(5)).expect("snapshot");
        assert!(snap.system.logical_cores > 0);
        assert_eq!(snap.cpu.per_core.len(), snap.system.logical_cores);
        assert!(snap.mem.total > 0);
        assert!(snap.process_count > 0);
        assert!(snap.processes.len() <= 10);
    }
}
