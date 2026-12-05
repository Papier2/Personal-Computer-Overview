//! Small `/proc` and `/sys` readers for things `sysinfo` doesn't expose.
//!
//! Every reader takes a root path so tests can point it at fixtures, never
//! needs root, and returns `None`/empty when a file is missing: hardware and
//! drivers differ, and a missing sensor is normal, not an error.

use std::fs;
use std::path::{Path, PathBuf};

/// Extra memory figures from `/proc/meminfo`, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemInfoExtra {
    pub free: u64,
    pub buffers: u64,
    /// Page cache + reclaimable slab (what btop and `free` call "cached").
    pub cached: u64,
    pub dirty: u64,
}

pub fn parse_meminfo(text: &str) -> MemInfoExtra {
    let mut m = MemInfoExtra::default();
    let mut sreclaimable = 0;
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(key), Some(val)) = (parts.next(), parts.next()) else { continue };
        let Ok(kib) = val.parse::<u64>() else { continue };
        let bytes = kib * 1024;
        match key {
            "MemFree:" => m.free = bytes,
            "Buffers:" => m.buffers = bytes,
            "Cached:" => m.cached = bytes,
            "SReclaimable:" => sreclaimable = bytes,
            "Dirty:" => m.dirty = bytes,
            _ => {}
        }
    }
    m.cached += sreclaimable;
    m
}

pub fn read_meminfo(proc_root: &Path) -> Option<MemInfoExtra> {
    fs::read_to_string(proc_root.join("meminfo")).ok().map(|t| parse_meminfo(&t))
}

/// Nice value (field 19) from `/proc/<pid>/stat`. The process name (field 2)
/// may contain spaces and parentheses, so parse from the last `)`.
pub fn parse_stat_nice(stat: &str) -> Option<i32> {
    let rest = &stat[stat.rfind(')')? + 1..];
    // After ")" fields start at 3 (state); nice is field 19 → index 16.
    rest.split_whitespace().nth(16)?.parse().ok()
}

pub fn read_nice(proc_root: &Path, pid: u32) -> Option<i32> {
    fs::read_to_string(proc_root.join(pid.to_string()).join("stat")).ok().and_then(|s| parse_stat_nice(&s))
}

fn read_trim(path: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn read_num<T: std::str::FromStr>(path: impl AsRef<Path>) -> Option<T> {
    read_trim(path)?.parse().ok()
}

// ---------------------------------------------------------------- battery

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BatterySnap {
    pub name: String,
    pub model: Option<String>,
    /// 0..=100
    pub percent: f32,
    /// "Charging", "Discharging", "Full", "Not charging", …
    pub status: String,
    /// Positive watts while charging or discharging.
    pub power_w: Option<f32>,
    /// Estimated time to empty (discharging) or full (charging).
    pub time_left_secs: Option<u64>,
    /// Full-charge capacity as a fraction of design capacity.
    pub health: Option<f32>,
    pub cycles: Option<u32>,
}

/// Reads every `type == Battery` entry under `/sys/class/power_supply`.
/// Peripheral batteries (mice, headsets: `scope == Device`) are skipped.
pub fn read_batteries(sys_root: &Path) -> Vec<BatterySnap> {
    let dir = sys_root.join("class/power_supply");
    let Ok(entries) = fs::read_dir(&dir) else { return Vec::new() };
    let mut out: Vec<BatterySnap> =
        entries.flatten().filter_map(|e| read_battery(&e.path(), &e.file_name().to_string_lossy())).collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn read_battery(p: &Path, name: &str) -> Option<BatterySnap> {
    if read_trim(p.join("type")).as_deref() != Some("Battery") {
        return None;
    }
    if read_trim(p.join("scope")).as_deref() == Some("Device") {
        return None;
    }
    let status = read_trim(p.join("status")).unwrap_or_else(|| "Unknown".into());
    // Energy (µWh) or charge (µAh) counters, depending on the driver.
    let (now, full, design, rate) = if p.join("energy_now").exists() {
        (
            read_num::<f64>(p.join("energy_now")),
            read_num::<f64>(p.join("energy_full")),
            read_num::<f64>(p.join("energy_full_design")),
            read_num::<f64>(p.join("power_now")),
        )
    } else {
        (
            read_num::<f64>(p.join("charge_now")),
            read_num::<f64>(p.join("charge_full")),
            read_num::<f64>(p.join("charge_full_design")),
            read_num::<f64>(p.join("current_now")),
        )
    };
    let percent = read_num::<f32>(p.join("capacity"))
        .or_else(|| Some((now? / full?) as f32 * 100.0))
        .unwrap_or(0.0)
        .clamp(0.0, 100.0);
    let power_w = if p.join("power_now").exists() {
        rate.map(|uw| (uw.abs() / 1e6) as f32)
    } else {
        // current (µA) × voltage (µV)
        rate.zip(read_num::<f64>(p.join("voltage_now"))).map(|(ua, uv)| (ua.abs() * uv / 1e12) as f32)
    }
    .filter(|w| *w > 0.0);
    let time_left_secs = match (status.as_str(), now, full, rate) {
        (_, _, _, Some(r)) if r.abs() < 1.0 => None,
        ("Discharging", Some(n), _, Some(r)) => Some((n / r.abs() * 3600.0) as u64),
        ("Charging", Some(n), Some(f), Some(r)) => Some(((f - n).max(0.0) / r.abs() * 3600.0) as u64),
        _ => None,
    };
    let health = full.zip(design).filter(|(_, d)| *d > 0.0).map(|(f, d)| (f / d) as f32);
    Some(BatterySnap {
        name: name.to_string(),
        model: read_trim(p.join("model_name")),
        percent,
        status,
        power_w,
        time_left_secs,
        health,
        cycles: read_num(p.join("cycle_count")).filter(|c| *c > 0),
    })
}

/// True when any AC adapter / USB-PD supply reports `online == 1`.
pub fn on_ac_power(sys_root: &Path) -> Option<bool> {
    let entries = fs::read_dir(sys_root.join("class/power_supply")).ok()?;
    let mut seen = false;
    for e in entries.flatten() {
        let p = e.path();
        if matches!(read_trim(p.join("type")).as_deref(), Some("Mains" | "USB")) {
            seen = true;
            if read_num::<u8>(p.join("online")) == Some(1) {
                return Some(true);
            }
        }
    }
    seen.then_some(false)
}

// ---------------------------------------------------------------- GPU extras

/// What the DRM/hwmon sysfs exposes per GPU beyond `sysinfo`'s usage/VRAM.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GpuExtra {
    /// PCI address, e.g. `0000:03:00.0`, to match `sysinfo::Gpu::pci()`.
    pub pci: String,
    pub driver: Option<String>,
    pub temp_c: Option<f32>,
    pub power_w: Option<f32>,
    pub power_cap_w: Option<f32>,
    pub core_mhz: Option<u32>,
    pub mem_mhz: Option<u32>,
    pub fan_rpm: Option<u32>,
    /// Busy % for drivers `sysinfo` doesn't read (it covers amdgpu + NVML).
    pub busy: Option<f32>,
}

/// Scans `/sys/class/drm/card*` for GPU hwmon sensors.
pub fn read_gpu_extras(sys_root: &Path) -> Vec<GpuExtra> {
    let Ok(entries) = fs::read_dir(sys_root.join("class/drm")) else { return Vec::new() };
    let mut out = Vec::new();
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !name.starts_with("card") || name.contains('-') {
            continue;
        }
        let dev = e.path().join("device");
        let Some(pci) =
            fs::canonicalize(&dev).ok().and_then(|p| p.file_name().map(|f| f.to_string_lossy().to_string()))
        else {
            continue;
        };
        if out.iter().any(|g: &GpuExtra| g.pci == pci) {
            continue;
        }
        let driver = fs::read_link(dev.join("driver"))
            .ok()
            .and_then(|p| p.file_name().map(|f| f.to_string_lossy().to_string()));
        let mut g = GpuExtra { pci, driver, ..Default::default() };
        if let Some(hw) = first_hwmon(&dev) {
            g.temp_c = read_num::<f32>(hw.join("temp1_input")).map(|m| m / 1000.0);
            g.power_w = read_num::<f64>(hw.join("power1_average"))
                .or_else(|| read_num::<f64>(hw.join("power1_input")))
                .map(|uw| (uw / 1e6) as f32);
            g.power_cap_w = read_num::<f64>(hw.join("power1_cap")).map(|uw| (uw / 1e6) as f32);
            g.core_mhz = read_num::<u64>(hw.join("freq1_input")).map(|hz| (hz / 1_000_000) as u32);
            g.mem_mhz = read_num::<u64>(hw.join("freq2_input")).map(|hz| (hz / 1_000_000) as u32);
            g.fan_rpm = read_num(hw.join("fan1_input"));
        }
        // Intel i915/xe current frequency lives on the card, not in hwmon.
        if g.core_mhz.is_none() {
            g.core_mhz = read_num(e.path().join("gt_act_freq_mhz"))
                .or_else(|| read_num(e.path().join("device/tile0/gt0/freq0/act_freq")))
                .filter(|f| *f > 0);
        }
        g.busy = read_num(dev.join("gpu_busy_percent"));
        out.push(g);
    }
    out.sort_by(|a, b| a.pci.cmp(&b.pci));
    out
}

fn first_hwmon(dev: &Path) -> Option<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dev.join("hwmon")).ok()?.flatten().map(|e| e.path()).collect();
    v.sort();
    v.into_iter().next()
}

// ---------------------------------------------------------------- system info

/// `PRETTY_NAME` from os-release, e.g. "Nobara Linux 42 (KDE Plasma)".
pub fn parse_os_release(text: &str) -> Option<String> {
    text.lines()
        .find_map(|l| l.strip_prefix("PRETTY_NAME="))
        .map(|v| v.trim().trim_matches('"').to_string())
        .filter(|s| !s.is_empty())
}

/// Desktop + session type from the environment, e.g. "KDE · wayland".
pub fn desktop_session() -> Option<String> {
    let de = std::env::var("XDG_CURRENT_DESKTOP").ok().filter(|s| !s.is_empty());
    let st = std::env::var("XDG_SESSION_TYPE").ok().filter(|s| !s.is_empty());
    match (de, st) {
        (Some(d), Some(s)) => Some(format!("{d} · {s}")),
        (d, s) => d.or(s),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meminfo() {
        let t = "MemTotal:       32000000 kB\nMemFree:         1000 kB\nBuffers:  200 kB\nCached:   3000 kB\nSwapCached: 5 kB\nSReclaimable:  100 kB\nDirty: 4 kB\n";
        let m = parse_meminfo(t);
        assert_eq!(m.free, 1000 * 1024);
        assert_eq!(m.buffers, 200 * 1024);
        assert_eq!(m.cached, 3100 * 1024);
        assert_eq!(m.dirty, 4 * 1024);
    }

    #[test]
    fn stat_nice_with_tricky_name() {
        let s = "1234 (Web Content (x)) S 1 1234 1234 0 -1 4194560 1 0 0 0 5 6 0 0 20 5 12 0 100 0 0";
        assert_eq!(parse_stat_nice(s), Some(5));
        assert_eq!(parse_stat_nice("garbage"), None);
    }

    #[test]
    fn os_release() {
        assert_eq!(
            parse_os_release("NAME=\"Nobara\"\nPRETTY_NAME=\"Nobara Linux 42 (KDE Plasma)\"\n").as_deref(),
            Some("Nobara Linux 42 (KDE Plasma)")
        );
        assert_eq!(parse_os_release("NAME=x"), None);
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vantage-sysmon-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    fn put(p: &Path, file: &str, v: &str) {
        fs::create_dir_all(p).unwrap();
        fs::write(p.join(file), v).unwrap();
    }

    #[test]
    fn battery_energy_discharging() {
        let root = tmp("bat");
        let b = root.join("class/power_supply/BAT0");
        put(&b, "type", "Battery\n");
        put(&b, "status", "Discharging\n");
        put(&b, "capacity", "50\n");
        put(&b, "energy_now", "25000000\n"); // 25 Wh
        put(&b, "energy_full", "50000000\n");
        put(&b, "energy_full_design", "62500000\n");
        put(&b, "power_now", "12500000\n"); // 12.5 W
        put(&b, "cycle_count", "120\n");
        let mouse = root.join("class/power_supply/hidpp_battery_0");
        put(&mouse, "type", "Battery\n");
        put(&mouse, "scope", "Device\n");
        let ac = root.join("class/power_supply/AC");
        put(&ac, "type", "Mains\n");
        put(&ac, "online", "0\n");

        let bats = read_batteries(&root);
        assert_eq!(bats.len(), 1, "peripheral batteries are skipped");
        let bat = &bats[0];
        assert_eq!(bat.percent, 50.0);
        assert_eq!(bat.power_w, Some(12.5));
        assert_eq!(bat.time_left_secs, Some(7200));
        assert_eq!(bat.health, Some(0.8));
        assert_eq!(bat.cycles, Some(120));
        assert_eq!(on_ac_power(&root), Some(false));
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn battery_charge_based_charging() {
        let root = tmp("bat2");
        let b = root.join("class/power_supply/BAT1");
        put(&b, "type", "Battery");
        put(&b, "status", "Charging");
        put(&b, "charge_now", "1000000"); // 1 Ah
        put(&b, "charge_full", "4000000");
        put(&b, "current_now", "1500000"); // 1.5 A
        put(&b, "voltage_now", "12000000"); // 12 V
        let bat = &read_batteries(&root)[0];
        assert_eq!(bat.percent, 25.0);
        assert_eq!(bat.power_w, Some(18.0));
        assert_eq!(bat.time_left_secs, Some(7200));
        assert_eq!(on_ac_power(&root), None);
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn missing_roots_are_empty() {
        let root = tmp("none");
        assert!(read_batteries(&root).is_empty());
        assert!(read_gpu_extras(&root).is_empty());
        assert!(read_meminfo(&root).is_none());
    }
}
