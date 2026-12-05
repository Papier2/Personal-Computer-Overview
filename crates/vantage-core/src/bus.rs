//! Data contracts that cross module boundaries.
//!
//! These are the ONLY types one workstream may rely on from another. The live
//! values are held in GPUI entities on the `vantage_ui::bus::Bus` global; this
//! file only defines their shape so it stays GUI-free and testable.
//!
//! Ownership:
//! * [`NowPlaying`]     – written by `vantage-player`, read by everyone
//!   (mini-player, accent colours, desktop MPRIS bridge).
//! * [`AudioLevels`]    – written by `vantage-audio`, read by panels that want
//!   audio-reactive accents.
//! * [`PlayerCommand`]  – sent by anyone (mini-player, media keys, desktop
//!   module), consumed by `vantage-player`.
//! * [`AccentSource`]   – written by `vantage-player` (album-art colour) and
//!   consumed by the theme in `vantage-ui`.
//!
//! Changing a type here is an architecture change: coordinate with the lead
//! thread first.

use std::path::PathBuf;
use std::time::Duration;

/// What is playing right now. `None` on the bus means nothing is loaded.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NowPlaying {
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Path to a cached image file (PNG/JPEG) for the album art, if any.
    pub art_path: Option<PathBuf>,
    pub position: Duration,
    pub duration: Option<Duration>,
    pub state: PlaybackState,
    /// 0.0..=1.0, the app's own playback volume (not the system volume).
    pub volume: f32,
    pub shuffle: bool,
    pub repeat: RepeatMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlaybackState {
    #[default]
    Stopped,
    Playing,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

/// Commands any module may send to the player.
#[derive(Debug, Clone, PartialEq)]
pub enum PlayerCommand {
    PlayPause,
    Play,
    Pause,
    Next,
    Previous,
    Stop,
    Seek(Duration),
    /// 0.0..=1.0
    SetVolume(f32),
    ToggleShuffle,
    CycleRepeat,
    /// Replace the queue with these files and start at `start`.
    PlayFiles {
        files: Vec<PathBuf>,
        start: usize,
    },
    Enqueue(Vec<PathBuf>),
}

/// One frame of audio analysis, published at display rate (~60 Hz) while
/// audio is active and not at all while silent.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AudioLevels {
    /// Smoothed spectrum bars, each 0.0..=1.0, low → high frequency.
    pub bars: Vec<f32>,
    /// Recent waveform samples, -1.0..=1.0, for oscilloscope views.
    pub waveform: Vec<f32>,
    /// Overall loudness 0.0..=1.0 (smoothed RMS).
    pub level: f32,
    /// Bass energy 0.0..=1.0, useful for "pulse on the beat" accents.
    pub bass: f32,
}

/// An RGB colour as plain data (no GPUI dependency).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub fn to_u32(self) -> u32 {
        ((self.0 as u32) << 16) | ((self.1 as u32) << 8) | self.2 as u32
    }

    /// Parses `"#rrggbb"` or `"rrggbb"`.
    pub fn parse_hex(s: &str) -> Option<Self> {
        let s = s.trim().trim_start_matches('#');
        if s.len() != 6 {
            return None;
        }
        let v = u32::from_str_radix(s, 16).ok()?;
        Some(Self((v >> 16) as u8, (v >> 8) as u8, v as u8))
    }

    pub fn to_hex(self) -> String {
        format!("#{:06x}", self.to_u32())
    }
}

/// Where the dynamic accent colour comes from right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccentSource {
    /// The user's configured accent from settings.
    Configured,
    /// Extracted from the current album art.
    AlbumArt(Rgb),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_roundtrip() {
        let c = Rgb::parse_hex("#7c5cff").unwrap();
        assert_eq!(c, Rgb(0x7c, 0x5c, 0xff));
        assert_eq!(c.to_hex(), "#7c5cff");
        assert!(Rgb::parse_hex("zzz").is_none());
    }
}
