//! `[modules.player]` settings and on-disk locations.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use vantage_core::bus::RepeatMode;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayerSettings {
    /// Scan the XDG music directory (usually `~/Music`).
    pub include_music_dir: bool,
    /// Extra directories to scan, in addition to `~/Music`.
    pub music_dirs: Vec<PathBuf>,
    /// Watch the music directories and refresh the library on changes.
    pub watch: bool,
    /// Player volume 0.0..=1.0 (the app's own volume, not the system's).
    pub volume: f32,
    pub shuffle: bool,
    pub repeat: RepeatSetting,
    /// Restore the last queue and position (paused) on start.
    pub resume: bool,
}

impl Default for PlayerSettings {
    fn default() -> Self {
        Self {
            include_music_dir: true,
            music_dirs: Vec::new(),
            watch: true,
            volume: 0.8,
            shuffle: false,
            repeat: RepeatSetting::Off,
            resume: true,
        }
    }
}

impl PlayerSettings {
    /// Every directory to scan, de-duplicated, existing ones only.
    pub fn library_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        if self.include_music_dir
            && let Some(d) = dirs::audio_dir().or_else(|| dirs::home_dir().map(|h| h.join("Music")))
        {
            dirs.push(d);
        }
        dirs.extend(self.music_dirs.iter().map(|d| expand_tilde(d)));
        let mut out: Vec<PathBuf> = Vec::new();
        for d in dirs {
            let d = d.canonicalize().unwrap_or(d);
            if d.is_dir() && !out.iter().any(|o| d.starts_with(o)) {
                out.retain(|o| !o.starts_with(&d));
                out.push(d);
            }
        }
        out
    }
}

fn expand_tilde(p: &std::path::Path) -> PathBuf {
    match (p.strip_prefix("~"), dirs::home_dir()) {
        (Ok(rest), Some(home)) => home.join(rest),
        _ => p.to_path_buf(),
    }
}

/// Serializable mirror of [`RepeatMode`] (the bus type stays serde-free).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepeatSetting {
    #[default]
    Off,
    All,
    One,
}

impl From<RepeatSetting> for RepeatMode {
    fn from(r: RepeatSetting) -> Self {
        match r {
            RepeatSetting::Off => RepeatMode::Off,
            RepeatSetting::All => RepeatMode::All,
            RepeatSetting::One => RepeatMode::One,
        }
    }
}

impl From<RepeatMode> for RepeatSetting {
    fn from(r: RepeatMode) -> Self {
        match r {
            RepeatMode::Off => RepeatSetting::Off,
            RepeatMode::All => RepeatSetting::All,
            RepeatMode::One => RepeatSetting::One,
        }
    }
}

/// `~/.cache/vantage` (library cache, extracted album art).
pub fn cache_dir() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("vantage")
}

/// `~/.local/share/vantage` (playlists).
pub fn data_dir() -> PathBuf {
    dirs::data_dir().unwrap_or_else(cache_dir).join("vantage")
}

/// `~/.local/state/vantage` (last queue / position).
pub fn state_dir() -> PathBuf {
    dirs::state_dir().unwrap_or_else(data_dir).join("vantage")
}

pub fn art_dir() -> PathBuf {
    cache_dir().join("art")
}

pub fn playlist_dir() -> PathBuf {
    data_dir().join("playlists")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_configs_load() {
        let s: PlayerSettings = toml::from_str("volume = 0.5").unwrap_or_default();
        assert_eq!(s.volume, 0.5);
        assert!(s.include_music_dir);
    }

    #[test]
    fn repeat_roundtrip() {
        for r in [RepeatMode::Off, RepeatMode::All, RepeatMode::One] {
            assert_eq!(RepeatMode::from(RepeatSetting::from(r)), r);
        }
    }
}
