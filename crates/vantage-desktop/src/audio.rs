//! System volume and output device, through the PulseAudio-compatible
//! `pactl` CLI that PipeWire ships (`pipewire-pulseaudio`, default on
//! Nobara/Fedora), with `wpctl` (WirePlumber) as a fallback for volume.
//!
//! Why CLIs and not D-Bus: PipeWire has no D-Bus control API, and linking
//! libpulse/libpipewire for a few calls adds C build deps to the whole app.
//! Both tools run as the user and return in a few milliseconds; we only call
//! them from the desktop service thread, never the UI thread.

use std::process::Command;

use anyhow::{Context as _, Result, bail};
use serde::Deserialize;

use crate::model::{AudioState, Sink};

/// PulseAudio's "100%" volume.
const PA_VOLUME_NORM: f32 = 65536.0;

#[derive(Deserialize)]
struct PactlSink {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    mute: bool,
    #[serde(default)]
    volume: std::collections::BTreeMap<String, PactlChannel>,
}

#[derive(Deserialize)]
struct PactlChannel {
    value: u32,
}

/// Parses `pactl -f json list sinks`.
pub fn parse_pactl_sinks(json: &str) -> Result<Vec<Sink>> {
    let raw: Vec<PactlSink> = serde_json::from_str(json).context("unexpected pactl JSON")?;
    Ok(raw
        .into_iter()
        .map(|s| {
            let n = s.volume.len().max(1) as f32;
            let avg = s.volume.values().map(|c| c.value as f32).sum::<f32>() / n;
            Sink {
                description: if s.description.is_empty() { s.name.clone() } else { s.description },
                name: s.name,
                volume: avg / PA_VOLUME_NORM,
                muted: s.mute,
            }
        })
        .collect())
}

/// Parses `wpctl get-volume @DEFAULT_AUDIO_SINK@`, e.g. `Volume: 0.40 [MUTED]`.
pub fn parse_wpctl_volume(out: &str) -> Option<(f32, bool)> {
    let rest = out.trim().strip_prefix("Volume:")?.trim();
    let num = rest.split_whitespace().next()?.parse().ok()?;
    Some((num, rest.contains("[MUTED]")))
}

fn run(cmd: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(cmd).args(args).output().with_context(|| format!("`{cmd}` not found"))?;
    if !out.status.success() {
        bail!("{cmd} failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn read() -> Result<AudioState, String> {
    match read_pactl() {
        Ok(s) => Ok(s),
        Err(pactl_err) => {
            log::debug!("pactl unavailable ({pactl_err:#}), trying wpctl");
            let out = run("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"])
                .map_err(|_| "No PipeWire tools found (install pipewire-utils)".to_string())?;
            let (volume, muted) = parse_wpctl_volume(&out).ok_or("Couldn't read wpctl output")?;
            let name = "@DEFAULT_AUDIO_SINK@".to_string();
            Ok(AudioState {
                sinks: vec![Sink { name: name.clone(), description: "Default output".into(), volume, muted }],
                default_sink: name,
            })
        }
    }
}

fn read_pactl() -> Result<AudioState> {
    let sinks = parse_pactl_sinks(&run("pactl", &["-f", "json", "list", "sinks"])?)?;
    let default_sink = run("pactl", &["get-default-sink"])?.trim().to_string();
    Ok(AudioState { sinks, default_sink })
}

fn is_wpctl_only(state: Option<&AudioState>) -> bool {
    state.is_some_and(|s| s.default_sink.starts_with('@'))
}

pub fn set_volume(fraction: f32, state: Option<&AudioState>) -> Result<()> {
    let f = fraction.clamp(0.0, 1.5);
    if is_wpctl_only(state) {
        run("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", &format!("{f:.2}")])?;
    } else {
        run("pactl", &["set-sink-volume", "@DEFAULT_SINK@", &format!("{}%", (f * 100.0).round())])?;
    }
    Ok(())
}

pub fn toggle_mute(state: Option<&AudioState>) -> Result<()> {
    if is_wpctl_only(state) {
        run("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"])?;
    } else {
        run("pactl", &["set-sink-mute", "@DEFAULT_SINK@", "toggle"])?;
    }
    Ok(())
}

/// Switches the default output. PipeWire moves streams that follow the
/// default (the usual case) along with it.
pub fn set_default_sink(name: &str) -> Result<()> {
    run("pactl", &["set-default-sink", name])?;
    Ok(())
}

/// Spawns `pactl subscribe` and calls `on_change` whenever a sink or the
/// server (default device) changes, so volume keys show up instantly instead
/// of on the next poll. Returns when `on_change` returns false or pactl exits.
pub fn watch(mut on_change: impl FnMut() -> bool) -> Result<()> {
    use std::io::{BufRead, BufReader};
    let mut child = Command::new("pactl")
        .arg("subscribe")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .context("`pactl` not found")?;
    let stdout = child.stdout.take().context("no stdout")?;
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        // "Event 'change' on sink #56", "Event 'change' on server #-1"
        if (line.contains(" sink #") || line.contains(" server")) && !on_change() {
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"[{"index":56,"state":"RUNNING","name":"alsa_output.pci-0000_0c_00.4.analog-stereo",
      "description":"Starship/Matisse HD Audio Controller Analog Stereo","driver":"PipeWire","mute":false,
      "volume":{"front-left":{"value":32768,"value_percent":"50%","db":"-18.06 dB"},
                "front-right":{"value":32768,"value_percent":"50%","db":"-18.06 dB"}},"balance":0},
      {"index":80,"name":"bluez_output.AA_BB.1","description":"","mute":true,
      "volume":{"mono":{"value":65536,"value_percent":"100%","db":"0.00 dB"}}}]"#;

    #[test]
    fn parses_pactl() {
        let sinks = parse_pactl_sinks(SAMPLE).unwrap();
        assert_eq!(sinks.len(), 2);
        assert!((sinks[0].volume - 0.5).abs() < 1e-4);
        assert!(!sinks[0].muted);
        assert!(sinks[0].description.starts_with("Starship"));
        // Empty description falls back to the name.
        assert_eq!(sinks[1].description, "bluez_output.AA_BB.1");
        assert!(sinks[1].muted);
        assert!((sinks[1].volume - 1.0).abs() < 1e-4);
    }

    #[test]
    fn parses_wpctl() {
        assert_eq!(parse_wpctl_volume("Volume: 0.40\n"), Some((0.40, false)));
        assert_eq!(parse_wpctl_volume("Volume: 1.00 [MUTED]\n"), Some((1.0, true)));
        assert_eq!(parse_wpctl_volume("garbage"), None);
    }
}
