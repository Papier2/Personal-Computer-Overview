//! Background sampling. Runs on its own OS thread so slow `/proc` scans never
//! stall the UI. Each tick builds a self-contained [`Snapshot`].
//!
//! Cost control:
//! * The process table (the expensive part: one `/proc/<pid>` walk per tick)
//!   is only scanned while a process panel has rendered recently
//!   ([`Demand`]). Hidden dashboard, mini-player mode or a minimised window ⇒
//!   no scans.
//! * Command lines and owners are read once per process, not every tick.
//! * Static facts (OS, CPU model, …) are read once at start.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sysinfo::{
    Components, CpuRefreshKind, Disks, Gpus, MemoryRefreshKind, Networks, ProcessRefreshKind,
    ProcessesToUpdate, RefreshKind, System, UpdateKind, Users,
};

use crate::linux::{self, BatterySnap, GpuExtra};

/// User-tunable sampler settings (`[modules.sysmon]` in config.toml).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SysmonSettings {
    /// Sample period in ms. 1000 is btop's default; lower costs more CPU.
    pub interval_ms: u64,
    /// Upper bound on processes sent to the UI per tick (sorted by CPU, then
    /// memory). The list is virtualised, so this only bounds memory/copying.
    pub max_processes: usize,
    /// Hide kernel threads (`kthreadd` children) from the process list.
    pub hide_kernel_threads: bool,
}

impl Default for SysmonSettings {
    fn default() -> Self {
        Self { interval_ms: 1000, max_processes: 400, hide_kernel_threads: true }
    }
}

/// Lets panels tell the sampler what's worth collecting. Cheap to clone.
#[derive(Clone, Debug, Default)]
pub struct Demand {
    /// Milliseconds since the Unix epoch of the last process-panel render.
    procs_seen_ms: Arc<AtomicU64>,
}

/// How long after the last render the process scan keeps going.
const DEMAND_GRACE: Duration = Duration::from_secs(3);

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

impl Demand {
    /// Call from a process panel's `render`.
    pub fn touch_processes(&self) {
        self.procs_seen_ms.store(now_ms(), Ordering::Relaxed);
    }

    pub fn wants_processes(&self) -> bool {
        now_ms().saturating_sub(self.procs_seen_ms.load(Ordering::Relaxed)) < DEMAND_GRACE.as_millis() as u64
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
    /// Empty when no process panel is visible; check `processes_sampled`.
    pub processes: Vec<ProcSnap>,
    pub processes_sampled: bool,
    pub process_count: usize,
    pub thread_count: usize,
    pub sensors: Vec<SensorSnap>,
    pub batteries: Vec<BatterySnap>,
    pub on_ac: Option<bool>,
    pub system: SystemInfo,
}

#[derive(Debug, Clone, Default)]
pub struct CpuSnap {
    /// 0..=100
    pub total: f32,
    /// 0..=100 per logical core
    pub per_core: Vec<f32>,
    /// MHz per logical core (0 when unknown).
    pub per_core_freq_mhz: Vec<u64>,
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
    /// `None` when `/proc/meminfo` couldn't be read.
    pub cached: Option<u64>,
    pub buffers: Option<u64>,
    pub free: Option<u64>,
    pub dirty: Option<u64>,
    pub swap_total: u64,
    pub swap_used: u64,
}

#[derive(Debug, Clone, Default)]
pub struct GpuSnap {
    /// PCI address (stable key for histories), or the model when unknown.
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub driver: Option<String>,
    /// 0..=100, `None` when the driver doesn't expose it to normal users.
    pub usage: Option<f32>,
    pub mem_used: Option<u64>,
    pub mem_total: Option<u64>,
    pub temp_c: Option<f32>,
    pub power_w: Option<f32>,
    pub power_cap_w: Option<f32>,
    pub core_mhz: Option<u32>,
    pub mem_mhz: Option<u32>,
    pub fan_rpm: Option<u32>,
}

#[derive(Debug, Clone, Default)]
pub struct DiskSnap {
    /// Device, e.g. `/dev/nvme0n1p3`.
    pub name: String,
    pub mount: String,
    /// Other mount points on the same device (btrfs subvolumes).
    pub other_mounts: Vec<String>,
    pub fs: String,
    pub total: u64,
    pub available: u64,
    pub removable: bool,
    pub read_bps: f64,
    pub write_bps: f64,
}

#[derive(Debug, Clone, Default)]
pub struct NetSnap {
    pub rx_bps: f64,
    pub tx_bps: f64,
    pub total_rx: u64,
    pub total_tx: u64,
    /// Busiest first, loopback excluded.
    pub interfaces: Vec<IfaceSnap>,
}

#[derive(Debug, Clone, Default)]
pub struct IfaceSnap {
    pub name: String,
    pub rx_bps: f64,
    pub tx_bps: f64,
    pub total_rx: u64,
    pub total_tx: u64,
    /// "192.168.1.20/24", IPv4 first.
    pub addrs: Vec<String>,
    pub mac: String,
}

#[derive(Debug, Clone, Default)]
pub struct ProcSnap {
    pub pid: u32,
    pub parent: Option<u32>,
    pub name: String,
    /// Full command line, space-joined (empty for kernel threads).
    pub cmd: String,
    pub user: String,
    /// Owned by the current user, so actions are allowed.
    pub own: bool,
    /// Single-letter state like `top`: R, S, D, Z, T, I.
    pub state: char,
    pub threads: usize,
    /// Percent of the whole machine (0..=100), not of one core.
    pub cpu: f32,
    pub mem: u64,
    pub nice: Option<i32>,
    pub run_time: Duration,
}

#[derive(Debug, Clone, Default)]
pub struct SensorSnap {
    pub label: String,
    pub temp_c: f32,
    /// Critical (or max) threshold if the driver reports one.
    pub critical_c: Option<f32>,
}

#[derive(Debug, Clone, Default)]
pub struct SystemInfo {
    pub hostname: String,
    pub os: String,
    pub kernel: String,
    pub arch: String,
    pub desktop: Option<String>,
    pub cpu_brand: String,
    pub logical_cores: usize,
    pub physical_cores: Option<usize>,
    pub max_freq_mhz: u64,
    pub gpu_names: Vec<String>,
    pub uptime: Duration,
    pub boot_time: u64,
}

/// Spawns the sampler thread. Snapshots arrive on the returned channel; the
/// thread exits when the receiver is dropped.
pub fn spawn(settings: SysmonSettings, demand: Demand) -> flume::Receiver<Snapshot> {
    let (tx, rx) = flume::bounded(2);
    thread::Builder::new()
        .name("vantage-sysmon".into())
        .spawn(move || run(settings, demand, tx))
        .expect("spawn sysmon thread");
    rx
}

fn run(settings: SysmonSettings, demand: Demand, tx: flume::Sender<Snapshot>) {
    let interval = Duration::from_millis(settings.interval_ms.clamp(250, 10_000));
    let proc_root = Path::new("/proc");
    let sys_root = Path::new("/sys");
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
    let users = Users::new_with_refreshed_list().ok();
    let me = crate::procctl::current_uid();
    let mut user_names: HashMap<u32, String> = HashMap::new();

    let mut info = SystemInfo {
        hostname: System::host_name().unwrap_or_default(),
        os: std::fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|t| linux::parse_os_release(&t))
            .or_else(|| System::long_os_version().ok())
            .unwrap_or_default(),
        kernel: System::kernel_version().unwrap_or_default(),
        arch: System::cpu_arch(),
        desktop: linux::desktop_session(),
        cpu_brand: sys.cpus().first().map(|c| c.brand().trim().to_string()).unwrap_or_default(),
        logical_cores: sys.cpus().len(),
        physical_cores: System::physical_core_count().ok(),
        max_freq_mhz: max_cpu_freq_mhz(sys_root),
        gpu_names: Vec::new(),
        uptime: Duration::ZERO,
        boot_time: System::boot_time().unwrap_or(0),
    };
    let cores = info.logical_cores.max(1) as f32;

    // CPU usage needs two samples; prime it.
    thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
    let mut last = Instant::now();
    // Process CPU% also needs two samples, so a scan that resumes after a
    // pause is held back one tick rather than showing zeros.
    let mut procs_primed = false;
    let mut tick: u64 = 0;

    loop {
        sys.refresh_cpu_specifics(CpuRefreshKind::everything());
        sys.refresh_memory();
        let want_procs = demand.wants_processes();
        if want_procs {
            sys.refresh_processes_specifics(
                ProcessesToUpdate::All,
                true,
                ProcessRefreshKind::nothing()
                    .with_cpu()
                    .with_memory()
                    .with_tasks()
                    .with_user(UpdateKind::OnlyIfNotSet)
                    .with_cmd(UpdateKind::OnlyIfNotSet),
            );
        } else {
            procs_primed = false;
        }
        let elapsed = last.elapsed().as_secs_f64().max(0.001);
        last = Instant::now();

        let mut snap = Snapshot::default();

        // CPU
        let cpus = sys.cpus();
        snap.cpu.total = sys.global_cpu_usage();
        snap.cpu.per_core = cpus.iter().map(|c| c.usage()).collect();
        snap.cpu.per_core_freq_mhz = cpus.iter().map(|c| c.frequency()).collect();
        let freqs: Vec<u64> = snap.cpu.per_core_freq_mhz.iter().copied().filter(|f| *f > 0).collect();
        snap.cpu.avg_freq_mhz =
            if freqs.is_empty() { 0 } else { freqs.iter().sum::<u64>() / freqs.len() as u64 };
        snap.cpu.max_freq_mhz = freqs.iter().copied().max().unwrap_or(0);
        if let Ok(l) = System::load_average() {
            snap.cpu.load_avg = [l.one, l.five, l.fifteen];
        }

        // Temperatures (hwmon). Labels vary by driver.
        if let Some(c) = components.as_mut() {
            // New sensors (e.g. a USB drive) are rare; relist every minute.
            if tick.is_multiple_of(60) && tick > 0 {
                c.refresh(true);
            } else {
                c.refresh(false);
            }
            snap.cpu.temp_c = pick_temp(c, &["tctl", "tdie", "package id 0", "cpu"]);
            snap.sensors = c
                .iter()
                .filter_map(|s| {
                    let t = s.temperature().filter(|t| t.is_finite() && *t > 0.0 && *t < 200.0)?;
                    Some(SensorSnap {
                        label: s.label().to_string(),
                        temp_c: t,
                        critical_c: s
                            .critical()
                            .or(s.max())
                            .filter(|c| c.is_finite() && *c > t.min(20.0) && *c < 200.0),
                    })
                })
                .collect();
            snap.sensors.sort_by(|a, b| a.label.cmp(&b.label));
        }

        // Memory
        let extra = linux::read_meminfo(proc_root);
        snap.mem = MemSnap {
            total: sys.total_memory(),
            used: sys.used_memory(),
            available: sys.available_memory(),
            cached: extra.map(|m| m.cached),
            buffers: extra.map(|m| m.buffers),
            free: extra.map(|m| m.free),
            dirty: extra.map(|m| m.dirty),
            swap_total: sys.total_swap(),
            swap_used: sys.used_swap(),
        };

        // GPUs: sysinfo (amdgpu sysfs / NVML / Vulkan) + our hwmon extras.
        if let Some(g) = gpus.as_mut() {
            g.refresh(true);
            let extras = linux::read_gpu_extras(sys_root);
            let fallback_temp = components
                .as_ref()
                .and_then(|c| pick_temp(c, &["amdgpu", "nvidia", "nouveau", "i915", "xe "]));
            snap.gpus = g
                .iter()
                .map(|gpu| {
                    let pci = gpu.pci().to_string();
                    let x = extras.iter().find(|e| e.pci.eq_ignore_ascii_case(&pci));
                    merge_gpu(gpu, pci, x, fallback_temp)
                })
                .collect();
            // GPUs sysinfo couldn't identify but whose sensors we can read.
            for x in &extras {
                if !snap.gpus.iter().any(|g| g.id.eq_ignore_ascii_case(&x.pci))
                    && (x.busy.is_some() || x.temp_c.is_some() || x.core_mhz.is_some())
                {
                    snap.gpus.push(GpuSnap {
                        id: x.pci.clone(),
                        name: x.driver.clone().unwrap_or_else(|| "GPU".into()),
                        driver: x.driver.clone(),
                        usage: x.busy,
                        temp_c: x.temp_c,
                        power_w: x.power_w,
                        power_cap_w: x.power_cap_w,
                        core_mhz: x.core_mhz,
                        mem_mhz: x.mem_mhz,
                        fan_rpm: x.fan_rpm,
                        ..Default::default()
                    });
                }
            }
            if info.gpu_names.is_empty() {
                info.gpu_names = snap.gpus.iter().map(|g| g.name.clone()).collect();
            }
        }

        // Disks: space + IO rate, per device.
        if let Some(d) = disks.as_mut() {
            // Re-list mounts every 10 s to notice USB drives.
            d.refresh(tick.is_multiple_of(10));
            let (disks, r, w) = collect_disks(d, elapsed);
            snap.disks = disks;
            snap.disk_read_bps = r;
            snap.disk_write_bps = w;
        }

        // Network
        if let Some(n) = networks.as_mut() {
            n.refresh(tick.is_multiple_of(10));
            for (name, data) in n.iter() {
                let name = name.to_string_lossy().to_string();
                if name == "lo" {
                    continue;
                }
                let mut addrs: Vec<_> = data.ip_networks().to_vec();
                addrs.sort_by_key(|a| (a.addr.is_ipv6(), a.addr));
                let iface = IfaceSnap {
                    rx_bps: data.received() as f64 / elapsed,
                    tx_bps: data.transmitted() as f64 / elapsed,
                    total_rx: data.total_received(),
                    total_tx: data.total_transmitted(),
                    addrs: addrs.iter().map(|a| format!("{}/{}", a.addr, a.prefix)).collect(),
                    mac: data.mac_address().to_string(),
                    name,
                };
                snap.net.rx_bps += iface.rx_bps;
                snap.net.tx_bps += iface.tx_bps;
                snap.net.total_rx += iface.total_rx;
                snap.net.total_tx += iface.total_tx;
                snap.net.interfaces.push(iface);
            }
            snap.net.interfaces.sort_by(|a, b| {
                (b.rx_bps + b.tx_bps)
                    .total_cmp(&(a.rx_bps + a.tx_bps))
                    .then(b.total_rx.cmp(&a.total_rx))
                    .then(a.name.cmp(&b.name))
            });
        }

        // Processes
        if want_procs {
            let procs = sys.processes();
            snap.process_count = procs.values().filter(|p| p.thread_kind().is_none()).count();
            snap.thread_count = procs.len();
            if procs_primed {
                let mut list: Vec<ProcSnap> = procs
                    .values()
                    .filter(|p| p.thread_kind().is_none())
                    .filter(|p| !(settings.hide_kernel_threads && is_kernel_thread(p)))
                    .map(|p| {
                        let uid = p.user_id().map(|u| **u);
                        let user = uid
                            .map(|uid| {
                                user_names
                                    .entry(uid)
                                    .or_insert_with(|| {
                                        users
                                            .as_ref()
                                            .and_then(|us| us.iter().find(|u| **u.id() == uid))
                                            .map(|u| u.name().to_string())
                                            .unwrap_or_else(|| uid.to_string())
                                    })
                                    .clone()
                            })
                            .unwrap_or_default();
                        ProcSnap {
                            pid: p.pid().as_u32(),
                            parent: p.parent().map(|p| p.as_u32()),
                            name: p.name().to_string_lossy().to_string(),
                            cmd: join_cmd(p.cmd()),
                            user,
                            own: uid == Some(me),
                            state: state_char(p.status()),
                            threads: p.tasks().map(|t| t.len()).unwrap_or(1).max(1),
                            cpu: p.cpu_usage() / cores,
                            mem: p.memory(),
                            nice: None,
                            run_time: Duration::from_secs(p.run_time()),
                        }
                    })
                    .collect();
                list.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(b.mem.cmp(&a.mem)));
                list.truncate(settings.max_processes.max(10));
                for p in &mut list {
                    p.nice = linux::read_nice(proc_root, p.pid);
                }
                snap.processes = list;
                snap.processes_sampled = true;
            }
            procs_primed = true;
        }

        // Battery (laptops; empty on desktops). Cheap, but no need every tick.
        snap.batteries = linux::read_batteries(sys_root);
        snap.on_ac = linux::on_ac_power(sys_root);

        info.uptime = Duration::from_secs(System::uptime().unwrap_or(0));
        snap.system = info.clone();

        if tx.send(snap).is_err() {
            return; // UI gone
        }
        tick = tick.wrapping_add(1);
        thread::sleep(interval.saturating_sub(last.elapsed()));
    }
}

fn merge_gpu(gpu: &sysinfo::Gpu, pci: String, x: Option<&GpuExtra>, fallback_temp: Option<f32>) -> GpuSnap {
    GpuSnap {
        name: gpu.model().unwrap_or("GPU").to_string(),
        vendor: gpu.vendor().unwrap_or("").to_string(),
        driver: x.and_then(|x| x.driver.clone()),
        usage: gpu.usage().or(x.and_then(|x| x.busy)),
        mem_used: gpu.used_memory(),
        mem_total: gpu.total_memory().filter(|t| *t > 0),
        temp_c: x.and_then(|x| x.temp_c).or(fallback_temp),
        power_w: x.and_then(|x| x.power_w),
        power_cap_w: x.and_then(|x| x.power_cap_w),
        core_mhz: x.and_then(|x| x.core_mhz),
        mem_mhz: x.and_then(|x| x.mem_mhz),
        fan_rpm: x.and_then(|x| x.fan_rpm),
        id: pci,
    }
}

/// Groups mounts by device (btrfs subvolumes share one), keeps the shortest
/// mount path as the label, and turns IO counters into rates.
fn collect_disks(d: &Disks, elapsed: f64) -> (Vec<DiskSnap>, f64, f64) {
    let mut by_dev: HashMap<String, DiskSnap> = HashMap::new();
    let mut counted = HashSet::new();
    let (mut total_r, mut total_w) = (0.0, 0.0);
    for disk in d.iter() {
        let mount = disk.mount_point().to_string_lossy().to_string();
        let name = disk.name().to_string_lossy().to_string();
        let u = disk.usage();
        let first = counted.insert(name.clone());
        let (r, w) = if first {
            (u.read_bytes as f64 / elapsed, u.written_bytes as f64 / elapsed)
        } else {
            (0.0, 0.0)
        };
        total_r += r;
        total_w += w;
        if mount.starts_with("/var/lib/") || mount.starts_with("/snap") || mount.starts_with("/run/") {
            continue;
        }
        let entry = by_dev.entry(name.clone()).or_insert_with(|| DiskSnap {
            name,
            mount: mount.clone(),
            fs: disk.file_system().to_string_lossy().to_string(),
            total: disk.total_space(),
            available: disk.available_space(),
            removable: disk.is_removable(),
            ..Default::default()
        });
        entry.read_bps += r;
        entry.write_bps += w;
        if mount != entry.mount {
            if mount.len() < entry.mount.len() {
                let old = std::mem::replace(&mut entry.mount, mount);
                entry.other_mounts.push(old);
            } else {
                entry.other_mounts.push(mount);
            }
        }
    }
    let mut v: Vec<DiskSnap> = by_dev.into_values().collect();
    for d in &mut v {
        d.other_mounts.sort();
    }
    v.sort_by(|a, b| a.mount.cmp(&b.mount));
    (v, total_r, total_w)
}

fn join_cmd(cmd: &[std::ffi::OsString]) -> String {
    let mut s = String::new();
    for (i, a) in cmd.iter().enumerate() {
        if i > 0 {
            s.push(' ');
        }
        s.push_str(&a.to_string_lossy());
        if s.len() > 512 {
            s.truncate(512);
            s.push('…');
            break;
        }
    }
    s
}

fn is_kernel_thread(p: &sysinfo::Process) -> bool {
    // Kernel threads have no command line and descend from kthreadd (pid 2).
    p.cmd().is_empty() && (p.pid().as_u32() == 2 || p.parent().map(|pp| pp.as_u32()) == Some(2))
}

fn state_char(s: sysinfo::ProcessStatus) -> char {
    use sysinfo::ProcessStatus as S;
    match s {
        S::Run => 'R',
        S::Sleep => 'S',
        S::UninterruptibleDiskSleep => 'D',
        S::Zombie => 'Z',
        S::Stop | S::Tracing => 'T',
        S::Idle => 'I',
        S::Dead => 'X',
        _ => '?',
    }
}

/// Highest `cpuinfo_max_freq` across cores, in MHz (0 if unknown).
fn max_cpu_freq_mhz(sys_root: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(sys_root.join("devices/system/cpu")) else { return 0 };
    entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("cpu"))
        .filter_map(|e| std::fs::read_to_string(e.path().join("cpufreq/cpuinfo_max_freq")).ok())
        .filter_map(|s| s.trim().parse::<u64>().ok())
        .max()
        .map(|khz| khz / 1000)
        .unwrap_or(0)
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
        let demand = Demand::default();
        demand.touch_processes();
        let rx = spawn(
            SysmonSettings { interval_ms: 250, max_processes: 10, ..Default::default() },
            demand.clone(),
        );
        let snap = rx.recv_timeout(Duration::from_secs(5)).expect("snapshot");
        assert!(snap.system.logical_cores > 0);
        assert_eq!(snap.cpu.per_core.len(), snap.system.logical_cores);
        assert_eq!(snap.cpu.per_core_freq_mhz.len(), snap.system.logical_cores);
        assert!(snap.mem.total > 0);
        assert!(snap.mem.cached.is_some(), "/proc/meminfo readable");
        assert!(snap.process_count > 0);
        // First tick only primes per-process CPU; the second has the list.
        demand.touch_processes();
        let snap = rx.recv_timeout(Duration::from_secs(5)).expect("second snapshot");
        assert!(snap.processes_sampled);
        assert!(!snap.processes.is_empty() && snap.processes.len() <= 10);
        let me = std::process::id();
        let _ = me; // the test binary may not be in the top 10 by CPU
        assert!(snap.processes.iter().all(|p| p.pid > 0 && !p.name.is_empty()));
    }

    #[test]
    fn skips_processes_without_demand() {
        let rx = spawn(SysmonSettings { interval_ms: 250, ..Default::default() }, Demand::default());
        let snap = rx.recv_timeout(Duration::from_secs(5)).expect("snapshot");
        assert!(!snap.processes_sampled);
        assert!(snap.processes.is_empty());
    }

    #[test]
    fn demand_expires() {
        let d = Demand::default();
        assert!(!d.wants_processes());
        d.touch_processes();
        assert!(d.wants_processes());
        d.procs_seen_ms.store(now_ms() - 10_000, Ordering::Relaxed);
        assert!(!d.wants_processes());
    }
}
