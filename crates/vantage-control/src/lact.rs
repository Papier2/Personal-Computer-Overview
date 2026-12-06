//! Client for the LACT daemon (`lactd`), which runs as root and exposes a
//! newline-delimited JSON API on `/run/lactd.sock`. Access is granted by the
//! daemon's `admin_group` (usually `wheel`) in `/etc/lact/config.yaml`; we
//! never change that ourselves.
//!
//! Changes use LACT's own safety net: `set_gpu_config` applies a config
//! that is auto-reverted after a few seconds (5 by default) unless we send
//! `confirm_pending_config`. The UI shows "Keep / Revert" during that time.
//!
//! Configs are handled as `serde_json::Value` so fields we don't touch
//! (clocks, voltage offsets, PMFW options…) round-trip unchanged.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::{Value, json};

pub const SOCKET: &str = "/run/lactd.sock";

#[derive(Debug, Clone, Default, PartialEq)]
pub enum LactStatus {
    #[default]
    NotInstalled,
    /// Socket exists but we may not connect (user not in LACT's admin group).
    NoAccess,
    Error(String),
    Connected,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LactGpu {
    pub id: String,
    pub name: String,
    /// Watts.
    pub power_cap: Option<f64>,
    pub power_cap_min: Option<f64>,
    pub power_cap_max: Option<f64>,
    pub power_cap_default: Option<f64>,
    pub power_now: Option<f64>,
    /// AMD only: auto / low / high / manual …
    pub perf_level: Option<String>,
    pub fan_custom: bool,
    pub fan_rpm: Option<u64>,
    pub temp_c: Option<f64>,
    pub config: Value,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LactState {
    pub status: LactStatus,
    pub gpus: Vec<LactGpu>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FanPreset {
    /// Hand fans back to the firmware/driver.
    Auto,
    Quiet,
    Balanced,
    Cool,
}

impl FanPreset {
    pub const ALL: [FanPreset; 4] = [FanPreset::Auto, FanPreset::Quiet, FanPreset::Balanced, FanPreset::Cool];

    pub fn label(self) -> &'static str {
        match self {
            FanPreset::Auto => "Auto",
            FanPreset::Quiet => "Quiet",
            FanPreset::Balanced => "Balanced",
            FanPreset::Cool => "Cool",
        }
    }

    /// Five points (RDNA3+ requires exactly five), temp °C → speed 0..1.
    /// Every curve reaches 100% by 80–85 °C so none of them can cook a GPU.
    fn curve(self) -> Option<[(u32, f64); 5]> {
        match self {
            FanPreset::Auto => None,
            FanPreset::Quiet => Some([(45, 0.2), (55, 0.3), (65, 0.45), (75, 0.7), (85, 1.0)]),
            FanPreset::Balanced => Some([(40, 0.3), (50, 0.4), (60, 0.55), (70, 0.75), (80, 1.0)]),
            FanPreset::Cool => Some([(40, 0.4), (50, 0.55), (60, 0.7), (70, 0.9), (80, 1.0)]),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    /// Watts; clamped to the device's min/max.
    PowerCap(f64),
    ResetPowerCap,
    PerfLevel(String),
    Fan(FanPreset),
}

fn request(sock: &Path, body: Value) -> Result<Value> {
    let mut s = UnixStream::connect(sock)?;
    s.set_read_timeout(Some(Duration::from_secs(3)))?;
    s.set_write_timeout(Some(Duration::from_secs(3)))?;
    let mut line = serde_json::to_vec(&body)?;
    line.push(b'\n');
    s.write_all(&line)?;
    let mut resp = String::new();
    BufReader::new(s).read_line(&mut resp)?;
    let v: Value = serde_json::from_str(&resp).context("bad LACT response")?;
    match v.get("status").and_then(Value::as_str) {
        Some("ok") => Ok(v.get("data").cloned().unwrap_or(Value::Null)),
        _ => Err(anyhow!("LACT: {}", v.get("data").map(|d| d.to_string()).unwrap_or_default())),
    }
}

fn cmd(sock: &Path, command: &str, args: Option<Value>) -> Result<Value> {
    let mut body = json!({ "command": command });
    if let Some(a) = args {
        body["args"] = a;
    }
    request(sock, body)
}

pub fn read(sock: &Path) -> LactState {
    if !sock.exists() {
        return LactState::default();
    }
    let devices = match cmd(sock, "list_devices", None) {
        Ok(d) => d,
        Err(e) => {
            let denied = e
                .downcast_ref::<std::io::Error>()
                .is_some_and(|io| io.kind() == std::io::ErrorKind::PermissionDenied);
            let status = if denied { LactStatus::NoAccess } else { LactStatus::Error(format!("{e:#}")) };
            return LactState { status, gpus: Vec::new() };
        }
    };
    let mut gpus = Vec::new();
    for d in devices.as_array().cloned().unwrap_or_default() {
        let id = d.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
        if id.is_empty() {
            continue;
        }
        let stats = cmd(sock, "device_stats", Some(json!({ "id": id }))).unwrap_or(Value::Null);
        let config = cmd(sock, "get_gpu_config", Some(json!({ "id": id }))).unwrap_or(Value::Null);
        gpus.push(gpu_from(id, d.get("name").and_then(Value::as_str).unwrap_or("GPU"), &stats, config));
    }
    LactState { status: LactStatus::Connected, gpus }
}

fn gpu_from(id: String, name: &str, stats: &Value, config: Value) -> LactGpu {
    let p = &stats["power"];
    let temp_c = stats["temps"]
        .as_object()
        .and_then(|t| t.get("edge").or_else(|| t.get("GPU")).or_else(|| t.values().next()))
        .and_then(|t| t.get("current"))
        .and_then(Value::as_f64);
    LactGpu {
        id,
        name: name.to_string(),
        power_cap: p["cap_current"].as_f64(),
        power_cap_min: p["cap_min"].as_f64(),
        power_cap_max: p["cap_max"].as_f64(),
        power_cap_default: p["cap_default"].as_f64(),
        power_now: p["average"].as_f64().or_else(|| p["current"].as_f64()),
        perf_level: stats["performance_level"].as_str().map(String::from),
        fan_custom: config["fan_control_enabled"].as_bool().unwrap_or(false),
        fan_rpm: stats["fan"]["speed_current"].as_u64(),
        temp_c,
        config,
    }
}

/// Applies `edit` to a copy of the GPU's config (pure, for testing).
pub fn edited_config(gpu: &LactGpu, edit: &Edit) -> Result<Value> {
    let mut cfg = if gpu.config.is_object() { gpu.config.clone() } else { json!({}) };
    match edit {
        Edit::PowerCap(w) => {
            let (lo, hi) = (gpu.power_cap_min.unwrap_or(1.0), gpu.power_cap_max.unwrap_or(f64::MAX));
            if !w.is_finite() || *w <= 0.0 {
                bail!("invalid power cap");
            }
            cfg["power_cap"] = json!(w.clamp(lo, hi).round());
        }
        Edit::ResetPowerCap => {
            if let Some(o) = cfg.as_object_mut() {
                o.remove("power_cap");
            }
        }
        Edit::PerfLevel(level) => {
            if !matches!(level.as_str(), "auto" | "low" | "high") {
                bail!("unsupported performance level {level}");
            }
            cfg["performance_level"] = json!(level);
        }
        Edit::Fan(preset) => match preset.curve() {
            None => cfg["fan_control_enabled"] = json!(false),
            Some(points) => {
                let curve: serde_json::Map<String, Value> =
                    points.iter().map(|(t, s)| (t.to_string(), json!(s))).collect();
                let mut fs =
                    cfg.get("fan_control_settings").cloned().filter(Value::is_object).unwrap_or_else(|| {
                        json!({
                            "static_speed": 0.5,
                            "temperature_key": "edge",
                            "interval_ms": 500,
                            "spindown_delay_ms": 5000,
                            "change_threshold": 2
                        })
                    });
                fs["mode"] = json!("curve");
                fs["curve"] = Value::Object(curve);
                cfg["fan_control_settings"] = fs;
                cfg["fan_control_enabled"] = json!(true);
            }
        },
    }
    Ok(cfg)
}

/// Sends the edited config. LACT applies it and reverts it automatically
/// unless [`confirm`] is called in time.
pub fn apply(sock: &Path, gpu: &LactGpu, edit: &Edit) -> Result<()> {
    let cfg = edited_config(gpu, edit)?;
    cmd(sock, "set_gpu_config", Some(json!({ "id": gpu.id, "config": cfg })))?;
    Ok(())
}

pub fn confirm(sock: &Path, keep: bool) -> Result<()> {
    let c = if keep { "confirm" } else { "revert" };
    cmd(sock, "confirm_pending_config", Some(json!({ "command": c })))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpu() -> LactGpu {
        LactGpu {
            id: "1002:744C".into(),
            power_cap_min: Some(200.0),
            power_cap_max: Some(339.0),
            config: json!({"power_cap": 263.0, "gpu_clock_offsets": {"0": -50}}),
            ..Default::default()
        }
    }

    #[test]
    fn power_cap_is_clamped_and_other_fields_kept() {
        let c = edited_config(&gpu(), &Edit::PowerCap(500.0)).unwrap();
        assert_eq!(c["power_cap"], json!(339.0));
        assert_eq!(c["gpu_clock_offsets"]["0"], json!(-50));
        let c = edited_config(&gpu(), &Edit::PowerCap(10.0)).unwrap();
        assert_eq!(c["power_cap"], json!(200.0));
        assert!(edited_config(&gpu(), &Edit::PowerCap(f64::NAN)).is_err());
        assert!(edited_config(&gpu(), &Edit::ResetPowerCap).unwrap().get("power_cap").is_none());
    }

    #[test]
    fn fan_presets_have_five_points_and_reach_full_speed() {
        let c = edited_config(&gpu(), &Edit::Fan(FanPreset::Quiet)).unwrap();
        assert_eq!(c["fan_control_enabled"], json!(true));
        let curve = c["fan_control_settings"]["curve"].as_object().unwrap();
        assert_eq!(curve.len(), 5);
        assert!(curve.values().any(|v| v.as_f64() == Some(1.0)));
        let c = edited_config(&gpu(), &Edit::Fan(FanPreset::Auto)).unwrap();
        assert_eq!(c["fan_control_enabled"], json!(false));
        assert!(edited_config(&gpu(), &Edit::PerfLevel("manual".into())).is_err());
    }

    #[test]
    fn talks_to_a_fake_daemon() {
        use std::os::unix::net::UnixListener;
        let dir = std::env::temp_dir().join(format!("vantage-lact-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("lactd.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let server = std::thread::spawn(move || {
            for conn in listener.incoming().take(3) {
                let mut conn = conn.unwrap();
                let mut line = String::new();
                BufReader::new(conn.try_clone().unwrap()).read_line(&mut line).unwrap();
                let req: Value = serde_json::from_str(&line).unwrap();
                let data = match req["command"].as_str().unwrap() {
                    "list_devices" => json!([{"id": "X", "name": "Test GPU"}]),
                    "device_stats" => {
                        json!({"power": {"cap_current": 250.0, "cap_min": 200.0, "cap_max": 300.0},
                                             "performance_level": "auto", "temps": {"edge": {"current": 51.0}},
                                             "fan": {"speed_current": 900}})
                    }
                    "get_gpu_config" => json!({"power_cap": 250.0}),
                    _ => Value::Null,
                };
                writeln!(conn, "{}", json!({"status": "ok", "data": data})).unwrap();
            }
        });
        let st = read(&sock);
        server.join().unwrap();
        assert_eq!(st.status, LactStatus::Connected);
        let g = &st.gpus[0];
        assert_eq!(
            (g.name.as_str(), g.power_cap, g.temp_c, g.fan_rpm),
            ("Test GPU", Some(250.0), Some(51.0), Some(900))
        );
        std::fs::remove_dir_all(dir).ok();
    }
}
