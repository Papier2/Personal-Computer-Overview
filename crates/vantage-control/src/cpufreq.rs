//! Read-only CPU/GPU tuning state from sysfs. Everything here is world-
//! readable; writing any of it needs root, so the UI shows it locked.

use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CpuTuning {
    pub driver: Option<String>,
    pub governor: Option<String>,
    pub epp: Option<String>,
    pub epp_available: Vec<String>,
    /// amd-pstate mode: active / passive / guided
    pub pstate_mode: Option<String>,
    pub boost: Option<bool>,
    pub min_khz: Option<u64>,
    pub max_khz: Option<u64>,
    pub hw_max_khz: Option<u64>,
    pub smt: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GpuTuning {
    pub card: String,
    /// amdgpu power_dpm_force_performance_level
    pub perf_level: Option<String>,
    /// Watts
    pub power_cap: Option<f64>,
    pub power_cap_max: Option<f64>,
}

fn read(p: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(p).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

pub fn cpu(root: &Path) -> CpuTuning {
    let cpu = root.join("devices/system/cpu");
    let pol = cpu.join("cpufreq/policy0");
    let boost = read(cpu.join("cpufreq/boost")).or_else(|| read(pol.join("boost"))).map(|v| v == "1");
    CpuTuning {
        driver: read(pol.join("scaling_driver")),
        governor: read(pol.join("scaling_governor")),
        epp: read(pol.join("energy_performance_preference")),
        epp_available: read(pol.join("energy_performance_available_preferences"))
            .map(|s| s.split_whitespace().map(String::from).collect())
            .unwrap_or_default(),
        pstate_mode: read(cpu.join("amd_pstate/status")),
        boost,
        min_khz: read(pol.join("scaling_min_freq")).and_then(|v| v.parse().ok()),
        max_khz: read(pol.join("scaling_max_freq")).and_then(|v| v.parse().ok()),
        hw_max_khz: read(pol.join("cpuinfo_max_freq")).and_then(|v| v.parse().ok()),
        smt: read(cpu.join("smt/control")),
    }
}

pub fn gpus(root: &Path) -> Vec<GpuTuning> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(root.join("class/drm")) else { return out };
    let mut cards: Vec<_> = rd
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with("card") && !n.contains('-'))
        .collect();
    cards.sort();
    for card in cards {
        let dev = root.join("class/drm").join(&card).join("device");
        let perf_level = read(dev.join("power_dpm_force_performance_level"));
        let hwmon = fs::read_dir(dev.join("hwmon"))
            .ok()
            .and_then(|mut r| r.next())
            .and_then(|e| e.ok())
            .map(|e| e.path());
        let watts = |f: &str| {
            hwmon
                .as_ref()
                .and_then(|h| read(h.join(f)))
                .and_then(|v| v.parse::<f64>().ok())
                .map(|uw| uw / 1e6)
        };
        let power_cap = watts("power1_cap");
        if perf_level.is_none() && power_cap.is_none() {
            continue;
        }
        out.push(GpuTuning { card, perf_level, power_cap, power_cap_max: watts("power1_cap_max") });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_fake_sysfs() {
        let root = std::env::temp_dir().join(format!("vantage-sysfs-{}", std::process::id()));
        let pol = root.join("devices/system/cpu/cpufreq/policy0");
        fs::create_dir_all(&pol).unwrap();
        fs::create_dir_all(root.join("devices/system/cpu/amd_pstate")).unwrap();
        fs::write(pol.join("scaling_driver"), "amd-pstate-epp\n").unwrap();
        fs::write(pol.join("energy_performance_preference"), "balance_performance\n").unwrap();
        fs::write(pol.join("energy_performance_available_preferences"), "default performance power\n")
            .unwrap();
        fs::write(pol.join("boost"), "1\n").unwrap();
        fs::write(root.join("devices/system/cpu/amd_pstate/status"), "active\n").unwrap();
        let hw = root.join("class/drm/card1/device/hwmon/hwmon3");
        fs::create_dir_all(&hw).unwrap();
        fs::create_dir_all(root.join("class/drm/card1-DP-1")).unwrap();
        fs::write(root.join("class/drm/card1/device/power_dpm_force_performance_level"), "auto\n").unwrap();
        fs::write(hw.join("power1_cap"), "263000000\n").unwrap();

        let c = cpu(&root);
        assert_eq!(c.driver.as_deref(), Some("amd-pstate-epp"));
        assert_eq!(c.epp_available.len(), 3);
        assert_eq!(c.boost, Some(true));
        assert_eq!(c.pstate_mode.as_deref(), Some("active"));
        let g = gpus(&root);
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].power_cap, Some(263.0));
        fs::remove_dir_all(root).ok();
    }
}
