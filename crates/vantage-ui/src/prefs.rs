//! UI preferences owned by the design system, stored in the user's config
//! under `[modules.ui]` (so no change to the core config schema is needed).
//!
//! Read with `UiPrefs::get(cx)`, write with `UiPrefs::update(cx, |p| ..)`,
//! which saves and rebuilds the theme.

use gpui::App;
use serde::{Deserialize, Serialize};

use crate::settings::Settings;

pub const MODULE_KEY: &str = "ui";

/// How live graphs are drawn. Applies to every `AreaGraph` unless the caller
/// pins a style with `.style(..)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GraphStyle {
    /// Smoothed curve with a soft gradient fill.
    #[default]
    Smooth,
    /// Straight segments with a fill; shows exact samples.
    Linear,
    /// Smoothed line only, no fill: calmest look.
    Line,
    /// One column per sample.
    Bars,
}

impl GraphStyle {
    pub const ALL: [GraphStyle; 4] =
        [GraphStyle::Smooth, GraphStyle::Linear, GraphStyle::Line, GraphStyle::Bars];

    pub fn label(self) -> &'static str {
        match self {
            GraphStyle::Smooth => "Smooth",
            GraphStyle::Linear => "Linear",
            GraphStyle::Line => "Line",
            GraphStyle::Bars => "Bars",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiPrefs {
    /// Palette family id, see `palette::PALETTES`.
    pub palette: String,
    pub graph_style: GraphStyle,
    /// Short, restrained transitions (sheet slide, accent cross-fade).
    pub animations: bool,
    /// Pick compact/comfortable density from the window width.
    pub auto_density: bool,
    /// Faint spectrum behind the mini-player (needs audio capture).
    pub mini_visualizer: bool,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            palette: "midnight".into(),
            graph_style: GraphStyle::Smooth,
            animations: true,
            auto_density: true,
            mini_visualizer: true,
        }
    }
}

impl UiPrefs {
    pub fn get(cx: &App) -> UiPrefs {
        Settings::get(cx).module(MODULE_KEY)
    }

    /// Changes, saves, and re-applies the theme.
    pub fn update(cx: &mut App, f: impl FnOnce(&mut UiPrefs)) {
        let mut p = Self::get(cx);
        f(&mut p);
        Settings::update(cx, |c| {
            if let Err(e) = c.set_module(MODULE_KEY, &p) {
                log::warn!("saving ui prefs failed: {e}");
            }
        });
        crate::theme::apply(cx);
    }
}

/// Window width (logical px) below which auto density switches to compact.
pub const AUTO_COMPACT_BELOW: f32 = 760.0;

#[cfg(test)]
mod tests {
    use super::*;
    use vantage_core::AppConfig;

    #[test]
    fn prefs_roundtrip_through_module_table() {
        let mut cfg = AppConfig::default();
        assert_eq!(cfg.module::<UiPrefs>(MODULE_KEY), UiPrefs::default());
        let p = UiPrefs { palette: "ember".into(), graph_style: GraphStyle::Bars, ..Default::default() };
        cfg.set_module(MODULE_KEY, &p).unwrap();
        let text = toml::to_string(&cfg).unwrap();
        let back: AppConfig = toml::from_str(&text).unwrap();
        assert_eq!(back.module::<UiPrefs>(MODULE_KEY), p);
    }
}
