//! User settings for the visualiser, stored under `[modules.audio]`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::dsp::DspConfig;

/// How a visualiser panel draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    /// Classic rounded bars with falling peak caps.
    #[default]
    Bars,
    /// Bars mirrored around the horizontal centre line.
    Mirrored,
    /// Smooth filled spectrum curve.
    Curve,
    /// Symmetric "wave packet": bass in the middle, treble towards both edges,
    /// mirrored top and bottom.
    Packet,
    /// Oscilloscope trace of the waveform.
    Scope,
}

impl Style {
    pub const ALL: [Style; 5] = [Style::Bars, Style::Mirrored, Style::Curve, Style::Packet, Style::Scope];

    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|s| *s == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }

    pub fn label(self) -> &'static str {
        match self {
            Style::Bars => "Bars",
            Style::Mirrored => "Mirrored",
            Style::Curve => "Curve",
            Style::Packet => "Wave packet",
            Style::Scope => "Scope",
        }
    }
}

/// Colour gradient for the visualiser (independent of the app palette;
/// `Accent` follows the app accent and album art).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Gradient {
    /// Follows the app accent (which follows album art when enabled).
    #[default]
    Accent,
    Aurora,
    Sunset,
    Ocean,
    Ember,
    Mono,
    /// `custom_gradient` from settings.
    Custom,
}

impl Gradient {
    pub const ALL: [Gradient; 7] = [
        Gradient::Accent,
        Gradient::Aurora,
        Gradient::Sunset,
        Gradient::Ocean,
        Gradient::Ember,
        Gradient::Mono,
        Gradient::Custom,
    ];

    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|s| *s == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }

    pub fn label(self) -> &'static str {
        match self {
            Gradient::Accent => "Accent",
            Gradient::Aurora => "Aurora",
            Gradient::Sunset => "Sunset",
            Gradient::Ocean => "Ocean",
            Gradient::Ember => "Ember",
            Gradient::Mono => "Mono",
            Gradient::Custom => "Custom",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSettings {
    /// Turn capture off entirely (no PipeWire stream is opened).
    pub enabled: bool,
    pub bars: usize,
    pub low_hz: f32,
    pub high_hz: f32,
    /// Gain multiplier on top of auto sensitivity, 0.05..=20.
    pub sensitivity: f32,
    pub auto_sensitivity: bool,
    /// Rise smoothing 0..=0.95.
    pub smoothing: f32,
    /// Fall speed, 0 = no gravity.
    pub gravity: f32,
    /// Neighbour smoothing ("monstercat"), 0 = off.
    pub monstercat: f32,
    /// Style of the main spectrum panel. Per-panel overrides live in `styles`.
    pub style: Style,
    /// Panel id → style, written when the user cycles a panel's style.
    pub styles: BTreeMap<String, Style>,
    pub gradient: Gradient,
    /// Hex colours (`#rrggbb`) for [`Gradient::Custom`], low → high frequency.
    pub custom_gradient: Vec<String>,
    /// Show falling peak caps on bar styles.
    pub peaks: bool,
    /// Optional PipeWire node name to capture instead of the default output,
    /// e.g. a specific sink or an app's stream. Empty = default output.
    pub target: String,
    /// Visualiser frames per second while audio plays (10..=60). Every frame
    /// repaints the window, so lower values save CPU/GPU and compositor work.
    pub fps: u32,
    /// Allow the microphone panel (`audio.mic`) to open the default input.
    /// The mic is only opened while that panel is on the dashboard.
    pub mic_enabled: bool,
    /// Optional PipeWire node name of a specific input for the mic panel.
    /// Empty = the default source.
    pub mic_target: String,
}

impl Default for AudioSettings {
    fn default() -> Self {
        let d = DspConfig::default();
        Self {
            enabled: true,
            bars: d.bars,
            low_hz: d.low_hz,
            high_hz: d.high_hz,
            sensitivity: d.sensitivity,
            auto_sensitivity: d.auto_sensitivity,
            smoothing: d.smoothing,
            gravity: d.gravity,
            monstercat: d.monstercat,
            style: Style::Bars,
            styles: BTreeMap::new(),
            gradient: Gradient::Accent,
            custom_gradient: vec!["#22d3ee".into(), "#7c6cff".into(), "#f472b6".into()],
            peaks: true,
            target: String::new(),
            fps: d.fps,
            mic_enabled: true,
            mic_target: String::new(),
        }
    }
}

impl AudioSettings {
    pub const MODULE: &'static str = "audio";

    pub fn dsp(&self) -> DspConfig {
        DspConfig {
            bars: self.bars,
            low_hz: self.low_hz,
            high_hz: self.high_hz,
            sensitivity: self.sensitivity,
            auto_sensitivity: self.auto_sensitivity,
            smoothing: self.smoothing,
            gravity: self.gravity,
            monstercat: self.monstercat,
            fps: self.fps,
            ..DspConfig::default()
        }
        .sanitized()
    }

    /// Style for a panel: its own override, else the module default.
    pub fn style_for(&self, panel_id: &str, fallback: Style) -> Style {
        self.styles.get(panel_id).copied().unwrap_or(fallback)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_and_partial_configs_load() {
        let s: AudioSettings = toml::from_str("bars = 32\nstyle = \"packet\"").unwrap();
        assert_eq!(s.bars, 32);
        assert_eq!(s.style, Style::Packet);
        assert!(s.enabled);
        let s: AudioSettings = toml::from_str("").unwrap();
        assert_eq!(s, AudioSettings::default());
    }

    #[test]
    fn roundtrip_and_cycle() {
        let mut s = AudioSettings::default();
        s.styles.insert("audio.wave".into(), Style::Scope);
        let back: AudioSettings = toml::from_str(&toml::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
        assert_eq!(back.style_for("audio.wave", Style::Bars), Style::Scope);
        assert_eq!(Style::Scope.next(), Style::Bars);
        assert_eq!(Gradient::Custom.next(), Gradient::Accent);
    }

    #[test]
    fn dsp_is_sanitized() {
        let s = AudioSettings { bars: 0, low_hz: -5.0, sensitivity: f32::NAN, ..Default::default() };
        let d = s.dsp();
        assert!(d.bars >= 4 && d.low_hz >= 10.0 && d.sensitivity == 1.0);
    }

    #[test]
    fn fps_defaults_and_clamps() {
        let s: AudioSettings = toml::from_str("").unwrap();
        assert_eq!(s.fps, 30);
        assert_eq!(AudioSettings { fps: 0, ..Default::default() }.dsp().fps, 10);
        assert_eq!(AudioSettings { fps: 240, ..Default::default() }.dsp().fps, 60);
        let s: AudioSettings = toml::from_str("fps = 45").unwrap();
        assert_eq!(s.dsp().fps, 45);
    }
}
