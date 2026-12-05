//! Design tokens. Every colour, size and radius in the app comes from here so
//! modules look like one product. Use `cx.theme()` in render code.
//!
//! Visual language: dark, low-contrast surfaces ("cards" floating on a near-
//! black background), one accent colour that can follow album art, a small
//! semantic palette for status, and a fixed chart palette for multi-series
//! graphs. Numbers use the monospace family so they don't jitter.

use gpui::{App, Global, Hsla, Pixels, Rgba, SharedString, hsla, px, rgb};
use vantage_core::bus::Rgb;
use vantage_core::config::{Appearance, ThemeMode};
use vantage_core::layout::Density;

#[derive(Debug, Clone)]
pub struct Theme {
    pub mode: ThemeMode,
    pub density: Density,

    // Surfaces
    pub background: Hsla,
    pub surface: Hsla,
    pub surface_raised: Hsla,
    pub surface_hover: Hsla,
    pub border: Hsla,
    pub border_strong: Hsla,

    // Text
    pub text: Hsla,
    pub text_muted: Hsla,
    pub text_faint: Hsla,

    // Accent (may change at runtime with album art)
    pub accent: Hsla,
    pub accent_configured: Hsla,
    /// Whether album art may override the accent (from settings).
    pub dynamic_accent: bool,
    /// 0.0..=1.0, set by the audio module; widgets may use it for subtle pulses.
    pub pulse: f32,

    // Semantic
    pub good: Hsla,
    pub warn: Hsla,
    pub bad: Hsla,
    pub info: Hsla,

    /// Distinct colours for multi-series graphs (cores, interfaces, disks).
    pub chart: [Hsla; 8],

    // Typography
    pub font_family: SharedString,
    pub mono_font_family: SharedString,

    // Opacity of the window background, 0.5..=1.0
    pub opacity: f32,
}

impl Global for Theme {}

/// Sizes that depend on density. Keep them small: space efficiency first.
#[derive(Debug, Clone, Copy)]
pub struct Metrics {
    /// Height of one layout row unit.
    pub row_height: Pixels,
    pub gap: Pixels,
    pub card_padding: Pixels,
    pub radius: Pixels,
    pub radius_small: Pixels,
    pub text_xs: Pixels,
    pub text_sm: Pixels,
    pub text_md: Pixels,
    pub text_lg: Pixels,
    pub text_xl: Pixels,
}

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

impl Theme {
    pub fn from_appearance(a: &Appearance, density: Density) -> Self {
        let accent: Hsla =
            Rgb::parse_hex(&a.accent).map(|c| rgb(c.to_u32()).into()).unwrap_or_else(|| c(0x7c6cff));
        let chart = [
            c(0x7c6cff), // violet
            c(0x38bdf8), // sky
            c(0x34d399), // emerald
            c(0xfbbf24), // amber
            c(0xf472b6), // pink
            c(0xa3e635), // lime
            c(0xfb7185), // rose
            c(0x2dd4bf), // teal
        ];
        let mut t = match a.theme {
            ThemeMode::Dark => Self {
                mode: ThemeMode::Dark,
                density,
                background: c(0x0b0c10),
                surface: c(0x14161c),
                surface_raised: c(0x1b1e26),
                surface_hover: c(0x222631),
                border: c(0x232733),
                border_strong: c(0x323848),
                text: c(0xe8eaf0),
                text_muted: c(0x9aa1b2),
                text_faint: c(0x5d6475),
                accent,
                accent_configured: accent,
                pulse: 0.0,
                dynamic_accent: a.dynamic_accent,
                good: c(0x34d399),
                warn: c(0xfbbf24),
                bad: c(0xf87171),
                info: c(0x38bdf8),
                chart,
                font_family: a.font_family.clone().into(),
                mono_font_family: a.mono_font_family.clone().into(),
                opacity: a.opacity,
            },
            ThemeMode::Light => Self {
                mode: ThemeMode::Light,
                density,
                background: c(0xeef0f4),
                surface: c(0xffffff),
                surface_raised: c(0xf6f7fa),
                surface_hover: c(0xeceef3),
                border: c(0xe1e4ea),
                border_strong: c(0xc9ced8),
                text: c(0x161922),
                text_muted: c(0x5b6273),
                text_faint: c(0x9aa1b2),
                accent,
                accent_configured: accent,
                pulse: 0.0,
                dynamic_accent: a.dynamic_accent,
                good: c(0x059669),
                warn: c(0xd97706),
                bad: c(0xdc2626),
                info: c(0x0284c7),
                chart,
                font_family: a.font_family.clone().into(),
                mono_font_family: a.mono_font_family.clone().into(),
                opacity: a.opacity,
            },
        };
        t.opacity = t.opacity.clamp(0.5, 1.0);
        t.chart[0] = accent;
        t
    }

    pub fn metrics(&self) -> Metrics {
        match self.density {
            Density::Compact => Metrics {
                row_height: px(118.),
                gap: px(6.),
                card_padding: px(8.),
                radius: px(10.),
                radius_small: px(5.),
                text_xs: px(10.),
                text_sm: px(11.),
                text_md: px(12.),
                text_lg: px(15.),
                text_xl: px(20.),
            },
            Density::Comfortable => Metrics {
                row_height: px(150.),
                gap: px(8.),
                card_padding: px(12.),
                radius: px(12.),
                radius_small: px(6.),
                text_xs: px(10.5),
                text_sm: px(12.),
                text_md: px(13.),
                text_lg: px(17.),
                text_xl: px(24.),
            },
        }
    }

    /// Picks good/warn/bad for a 0..=1 load value.
    pub fn load_color(&self, fraction: f32) -> Hsla {
        if fraction >= 0.9 {
            self.bad
        } else if fraction >= 0.7 {
            self.warn
        } else {
            self.accent
        }
    }

    /// Temperature colouring in °C.
    pub fn temp_color(&self, celsius: f32) -> Hsla {
        if celsius >= 85.0 {
            self.bad
        } else if celsius >= 70.0 {
            self.warn
        } else {
            self.text_muted
        }
    }

    /// Background colour with the configured window opacity applied.
    pub fn window_background(&self) -> Hsla {
        self.background.opacity(self.opacity)
    }

    /// Overrides the accent (e.g. from album art). `None` restores the configured one.
    pub fn set_dynamic_accent(&mut self, color: Option<Rgb>) {
        self.accent = match color {
            Some(c) if self.dynamic_accent => rgb(c.to_u32()).into(),
            _ => self.accent_configured,
        };
        self.chart[0] = self.accent;
    }
}

/// `cx.theme()` from any context that derefs to `App`.
pub trait ActiveTheme {
    fn theme(&self) -> &Theme;
}

impl ActiveTheme for App {
    fn theme(&self) -> &Theme {
        self.global::<Theme>()
    }
}

/// Linear interpolation between two colours (in HSLA; fine for nearby hues).
pub fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let t = t.clamp(0.0, 1.0);
    let ra: Rgba = a.into();
    let rb: Rgba = b.into();
    Rgba {
        r: ra.r + (rb.r - ra.r) * t,
        g: ra.g + (rb.g - ra.g) * t,
        b: ra.b + (rb.b - ra.b) * t,
        a: ra.a + (rb.a - ra.a) * t,
    }
    .into()
}

pub fn transparent() -> Hsla {
    hsla(0., 0., 0., 0.)
}
