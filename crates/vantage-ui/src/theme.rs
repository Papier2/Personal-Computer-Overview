//! Design tokens. Every colour, size and radius in the app comes from here so
//! modules look like one product. Use `cx.theme()` in render code.
//!
//! Visual language: dark, low-contrast surfaces ("cards" floating on a near-
//! black background), one accent colour that can follow album art, a small
//! semantic palette for status, and a fixed chart palette for multi-series
//! graphs. Numbers use the monospace family so they don't jitter.
//!
//! Colours come from a palette family (`palette.rs`) in dark or light mode;
//! the accent is contrast-checked against the palette so album art can never
//! make lines or text unreadable. Rebuild with [`apply`] after changing
//! settings; change the accent at runtime with [`animate_accent`].

use std::time::Duration;

use gpui::{App, Global, Hsla, Pixels, Rgba, SharedString, hsla, px, rgb};
use vantage_core::AppConfig;
use vantage_core::bus::Rgb;
use vantage_core::config::{Appearance, ThemeMode};
use vantage_core::layout::Density;

use crate::palette::{self, Swatch, readable_accent, rgb_of};
use crate::prefs::{GraphStyle, UiPrefs};

#[derive(Debug, Clone)]
pub struct Theme {
    pub mode: ThemeMode,
    pub density: Density,
    /// Palette family id (`palette::PALETTES`).
    pub palette: &'static str,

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
    /// Whether audio may pulse accents (from settings).
    pub audio_reactive: bool,
    /// 0.0..=1.0, set by the audio module; widgets may use it for subtle pulses.
    pub pulse: f32,

    // Semantic
    pub good: Hsla,
    pub warn: Hsla,
    pub bad: Hsla,
    pub info: Hsla,

    /// Distinct colours for multi-series graphs (cores, interfaces, disks).
    /// Slot 0 always equals `accent`.
    pub chart: [Hsla; 8],

    /// Default look of `graph::AreaGraph`.
    pub graph_style: GraphStyle,
    /// Restrained transitions on/off.
    pub animations: bool,

    // Typography
    pub font_family: SharedString,
    pub mono_font_family: SharedString,

    // Opacity of the window background, 0.5..=1.0
    pub opacity: f32,

    /// Bumped on every accent change so a running cross-fade can tell it's stale.
    accent_generation: u64,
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

fn hsla_of(c: Rgb) -> Hsla {
    rgb(c.to_u32()).into()
}

/// Minimum contrast of the accent against card surfaces (WCAG graphics: 3:1).
const ACCENT_MIN_CONTRAST: f32 = 3.0;

impl Theme {
    /// Builds the theme from the whole config: core appearance + `[modules.ui]`.
    pub fn from_config(cfg: &AppConfig) -> Self {
        let prefs: UiPrefs = cfg.module(crate::prefs::MODULE_KEY);
        Self::build(&cfg.appearance, cfg.layout.density, &prefs)
    }

    /// Kept for callers that only have the appearance block (default palette).
    pub fn from_appearance(a: &Appearance, density: Density) -> Self {
        Self::build(a, density, &UiPrefs::default())
    }

    pub fn build(a: &Appearance, density: Density, prefs: &UiPrefs) -> Self {
        let pal = palette::palette(&prefs.palette);
        let s: &Swatch = pal.swatch(a.theme);
        let accent_rgb = Rgb::parse_hex(&a.accent).unwrap_or(Rgb(0x7c, 0x6c, 0xff));
        let accent = hsla_of(readable_accent(accent_rgb, rgb_of(s.surface), ACCENT_MIN_CONTRAST));
        let mut chart = s.chart.map(c);
        chart[0] = accent;
        Self {
            mode: a.theme,
            density,
            palette: pal.id,
            background: c(s.background),
            surface: c(s.surface),
            surface_raised: c(s.surface_raised),
            surface_hover: c(s.surface_hover),
            border: c(s.border),
            border_strong: c(s.border_strong),
            text: c(s.text),
            text_muted: c(s.text_muted),
            text_faint: c(s.text_faint),
            accent,
            accent_configured: accent,
            dynamic_accent: a.dynamic_accent,
            audio_reactive: a.audio_reactive,
            pulse: 0.0,
            good: c(s.good),
            warn: c(s.warn),
            bad: c(s.bad),
            info: c(s.info),
            chart,
            graph_style: prefs.graph_style,
            animations: prefs.animations,
            font_family: a.font_family.clone().into(),
            mono_font_family: a.mono_font_family.clone().into(),
            opacity: a.opacity.clamp(0.5, 1.0),
            accent_generation: 0,
        }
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

    /// The accent brightened by the current audio pulse (if audio-reactive is
    /// on). Use for small glows/borders in views that repaint with audio.
    pub fn accent_pulsed(&self) -> Hsla {
        if !self.audio_reactive || self.pulse <= 0.0 {
            return self.accent;
        }
        let lift = if self.mode == ThemeMode::Dark { 0.18 } else { -0.12 };
        let mut a = self.accent;
        a.l = (a.l + lift * self.pulse).clamp(0.0, 1.0);
        a
    }

    /// A very faint wash of the accent for tinted backgrounds (selected rows,
    /// the mini-player gradient).
    pub fn accent_wash(&self) -> Hsla {
        self.accent.opacity(if self.mode == ThemeMode::Dark { 0.12 } else { 0.10 })
    }

    /// Target colour for an album-art accent (`None` → configured accent),
    /// adjusted for contrast against this palette.
    pub fn accent_for(&self, color: Option<Rgb>) -> Hsla {
        match color {
            Some(c) if self.dynamic_accent => {
                let surface: Rgba = self.surface.into();
                let surf = Rgb(
                    (surface.r * 255.0).round() as u8,
                    (surface.g * 255.0).round() as u8,
                    (surface.b * 255.0).round() as u8,
                );
                hsla_of(readable_accent(c, surf, ACCENT_MIN_CONTRAST))
            }
            _ => self.accent_configured,
        }
    }

    /// Overrides the accent immediately (e.g. from album art). `None` restores
    /// the configured one. Prefer [`animate_accent`] from app code.
    pub fn set_dynamic_accent(&mut self, color: Option<Rgb>) {
        self.accent_generation += 1;
        self.set_accent(self.accent_for(color));
    }

    fn set_accent(&mut self, accent: Hsla) {
        self.accent = accent;
        self.chart[0] = accent;
    }
}

/// Rebuilds the theme from settings (palette, mode, accent, density, prefs),
/// keeping any album-art accent and the current pulse, and repaints.
pub fn apply(cx: &mut App) {
    let mut theme = Theme::from_config(crate::settings::Settings::get(cx));
    if let Some(old) = cx.try_global::<Theme>() {
        if old.accent != old.accent_configured && theme.dynamic_accent {
            theme.set_accent(old.accent);
        }
        theme.pulse = old.pulse;
        theme.accent_generation = old.accent_generation;
    }
    cx.set_global(theme);
    cx.refresh_windows();
}

/// Cross-fades the accent to the album colour (or back to the configured one)
/// over ~400 ms, or switches instantly when animations are off.
pub fn animate_accent(cx: &mut App, color: Option<Rgb>) {
    let theme = cx.global_mut::<Theme>();
    let target = theme.accent_for(color);
    if target == theme.accent {
        return;
    }
    theme.accent_generation += 1;
    let generation = theme.accent_generation;
    if !theme.animations {
        theme.set_accent(target);
        cx.refresh_windows();
        return;
    }
    let from = theme.accent;
    const STEPS: u32 = 16;
    cx.spawn(async move |cx| {
        for i in 1..=STEPS {
            cx.background_executor().timer(Duration::from_millis(25)).await;
            let t = ease_out(i as f32 / STEPS as f32);
            let alive = cx.update(|cx| {
                let theme = cx.global_mut::<Theme>();
                if theme.accent_generation != generation {
                    return false;
                }
                theme.set_accent(mix(from, target, t));
                cx.refresh_windows();
                true
            });
            if !matches!(alive, Ok(true)) {
                break;
            }
        }
    })
    .detach();
}

fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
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
