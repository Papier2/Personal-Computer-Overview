//! Persisted settings, stored as TOML at `$XDG_CONFIG_HOME/vantage/config.toml`.
//!
//! Core settings (appearance, layout, window) are typed here. Each module gets
//! its own free-form table under `[modules.<name>]` and owns its schema, so a
//! workstream can add settings without editing this file:
//!
//! ```ignore
//! #[derive(Serialize, Deserialize, Default)]
//! struct PlayerSettings { music_dirs: Vec<PathBuf> }
//! let s: PlayerSettings = config.module("player");
//! config.set_module("player", &s)?;
//! ```

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::layout::Layout;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AppConfig {
    pub appearance: Appearance,
    pub window: WindowConfig,
    pub layout: Layout,
    /// Per-module settings tables, keyed by module name.
    pub modules: toml::Table,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub theme: ThemeMode,
    /// `#rrggbb`
    pub accent: String,
    /// Follow album-art colour while music plays.
    pub dynamic_accent: bool,
    /// Let audio levels subtly pulse accents.
    pub audio_reactive: bool,
    pub font_family: String,
    pub mono_font_family: String,
    /// Window background opacity, 0.5..=1.0 (needs a compositor; KWin has one).
    pub opacity: f32,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Dark,
            accent: "#7c6cff".into(),
            dynamic_accent: true,
            audio_reactive: true,
            // Nobara/Fedora KDE ships Noto by default.
            font_family: "Noto Sans".into(),
            mono_font_family: "Noto Sans Mono".into(),
            opacity: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ViewMode {
    #[default]
    Dashboard,
    Mini,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowConfig {
    pub mode: ViewMode,
    pub width: f32,
    pub height: f32,
    pub mini_width: f32,
    pub mini_height: f32,
    /// Keep the mini-player above other windows (best effort under Wayland).
    pub mini_always_on_top: bool,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            mode: ViewMode::Dashboard,
            width: 1100.0,
            height: 720.0,
            mini_width: 380.0,
            mini_height: 112.0,
            mini_always_on_top: true,
        }
    }
}

impl AppConfig {
    /// `$XDG_CONFIG_HOME/vantage/config.toml` (usually `~/.config/vantage`).
    pub fn default_path() -> PathBuf {
        dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("vantage").join("config.toml")
    }

    /// Loads config from `path`. A missing file yields defaults; a broken file
    /// is backed up to `config.toml.bad` and defaults are used, so a typo never
    /// stops the app from starting.
    pub fn load(path: &Path) -> Self {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(_) => return Self::default(),
        };
        match toml::from_str::<Self>(&text) {
            Ok(mut cfg) => {
                cfg.layout.sanitize();
                cfg
            }
            Err(err) => {
                log::warn!("config at {} is invalid ({err}); using defaults", path.display());
                let _ = std::fs::copy(path, path.with_extension("toml.bad"));
                Self::default()
            }
        }
    }

    /// Writes atomically (temp file + rename) so a crash never truncates it.
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let text = toml::to_string_pretty(self)?;
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Reads a module's settings table, falling back to `T::default()`.
    pub fn module<T: DeserializeOwned + Default>(&self, name: &str) -> T {
        self.modules.get(name).and_then(|v| v.clone().try_into().ok()).unwrap_or_default()
    }

    pub fn set_module<T: Serialize>(&mut self, name: &str, value: &T) -> Result<()> {
        let v = toml::Value::try_from(value)?;
        self.modules.insert(name.to_string(), v);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
    struct Demo {
        dirs: Vec<String>,
        rate_ms: u64,
    }

    #[test]
    fn roundtrip_and_module_tables() {
        let dir = std::env::temp_dir().join(format!("vantage-test-{}", std::process::id()));
        let path = dir.join("config.toml");
        let mut cfg = AppConfig::default();
        cfg.set_module("demo", &Demo { dirs: vec!["~/Music".into()], rate_ms: 500 }).unwrap();
        cfg.save(&path).unwrap();
        let back = AppConfig::load(&path);
        assert_eq!(back, cfg);
        assert_eq!(back.module::<Demo>("demo").rate_ms, 500);
        assert_eq!(back.module::<Demo>("missing"), Demo::default());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn broken_file_falls_back() {
        let dir = std::env::temp_dir().join(format!("vantage-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, "layout = 5 [[[").unwrap();
        assert_eq!(AppConfig::load(&path), AppConfig::default());
        assert!(path.with_extension("toml.bad").exists());
        std::fs::remove_dir_all(dir).ok();
    }
}
