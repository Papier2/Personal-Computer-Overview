//! The live, persisted [`AppConfig`] as a GPUI global.
//!
//! * Read: `Settings::get(cx).layout`, or a module's table with
//!   `Settings::get(cx).module::<MySettings>("mymodule")`.
//! * Write: `Settings::update(cx, |cfg| ...)` — applies, saves to disk, and
//!   repaints. Saving is cheap (small TOML file, atomic rename).

use std::path::PathBuf;

use gpui::{App, Global};
use vantage_core::AppConfig;

pub struct Settings {
    config: AppConfig,
    path: PathBuf,
}

impl Global for Settings {}

impl Settings {
    pub fn init(cx: &mut App, path: PathBuf) {
        let config = AppConfig::load(&path);
        cx.set_global(Settings { config, path });
    }

    pub fn get(cx: &App) -> &AppConfig {
        &cx.global::<Self>().config
    }

    pub fn update(cx: &mut App, f: impl FnOnce(&mut AppConfig)) {
        let s = cx.global_mut::<Self>();
        f(&mut s.config);
        s.config.layout.sanitize();
        if let Err(e) = s.config.save(&s.path) {
            log::warn!("saving settings to {} failed: {e}", s.path.display());
        }
        cx.refresh_windows();
    }

    /// Changes config in memory only (e.g. window size while dragging);
    /// call [`Settings::save`] later.
    pub fn update_unsaved(cx: &mut App, f: impl FnOnce(&mut AppConfig)) {
        f(&mut cx.global_mut::<Self>().config);
    }

    pub fn save(cx: &App) {
        let s = cx.global::<Self>();
        if let Err(e) = s.config.save(&s.path) {
            log::warn!("saving settings to {} failed: {e}", s.path.display());
        }
    }
}
