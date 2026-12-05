//! Colour palettes and colour maths, GUI-free so it can be unit tested.
//!
//! A *palette family* (Midnight, Graphite, Abyss, Ember) defines a dark and a
//! light variant, so the light/dark toggle and the palette choice are
//! independent. The accent is chosen separately (settings or album art) and
//! is always run through [`readable_accent`] so it stays legible on the
//! palette's surfaces, whatever colour the album cover throws at us.

use vantage_core::bus::Rgb;
use vantage_core::config::ThemeMode;

/// Surface/text/semantic colours for one mode of one palette, as `0xrrggbb`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Swatch {
    pub background: u32,
    pub surface: u32,
    pub surface_raised: u32,
    pub surface_hover: u32,
    pub border: u32,
    pub border_strong: u32,
    pub text: u32,
    pub text_muted: u32,
    pub text_faint: u32,
    pub good: u32,
    pub warn: u32,
    pub bad: u32,
    pub info: u32,
    /// Multi-series chart colours. Slot 0 is replaced by the live accent.
    pub chart: [u32; 8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    /// Stable id stored in settings. Never rename.
    pub id: &'static str,
    pub name: &'static str,
    pub dark: Swatch,
    pub light: Swatch,
}

impl Palette {
    pub fn swatch(&self, mode: ThemeMode) -> &Swatch {
        match mode {
            ThemeMode::Dark => &self.dark,
            ThemeMode::Light => &self.light,
        }
    }
}

const CHART_DARK: [u32; 8] = [0x7c6cff, 0x38bdf8, 0x34d399, 0xfbbf24, 0xf472b6, 0xa3e635, 0xfb7185, 0x2dd4bf];
const CHART_LIGHT: [u32; 8] =
    [0x6d5dfc, 0x0284c7, 0x059669, 0xd97706, 0xdb2777, 0x65a30d, 0xe11d48, 0x0d9488];

const fn dark(s: [u32; 9]) -> Swatch {
    Swatch {
        background: s[0],
        surface: s[1],
        surface_raised: s[2],
        surface_hover: s[3],
        border: s[4],
        border_strong: s[5],
        text: s[6],
        text_muted: s[7],
        text_faint: s[8],
        good: 0x34d399,
        warn: 0xfbbf24,
        bad: 0xf87171,
        info: 0x38bdf8,
        chart: CHART_DARK,
    }
}

const fn light(s: [u32; 9]) -> Swatch {
    Swatch {
        background: s[0],
        surface: s[1],
        surface_raised: s[2],
        surface_hover: s[3],
        border: s[4],
        border_strong: s[5],
        text: s[6],
        text_muted: s[7],
        text_faint: s[8],
        good: 0x059669,
        warn: 0xb45309,
        bad: 0xdc2626,
        info: 0x0284c7,
        chart: CHART_LIGHT,
    }
}

/// All built-in palettes. The first is the default.
pub const PALETTES: &[Palette] = &[
    Palette {
        id: "midnight",
        name: "Midnight",
        dark: dark([
            0x0b0c10, 0x14161c, 0x1b1e26, 0x222631, 0x232733, 0x323848, 0xe8eaf0, 0x9aa1b2, 0x646b7d,
        ]),
        light: light([
            0xeef0f4, 0xffffff, 0xf6f7fa, 0xeceef3, 0xe1e4ea, 0xc9ced8, 0x161922, 0x5b6273, 0x868d9e,
        ]),
    },
    Palette {
        id: "graphite",
        name: "Graphite",
        dark: dark([
            0x0c0c0d, 0x161617, 0x1e1e20, 0x262629, 0x27272a, 0x3a3a3f, 0xececee, 0xa1a1a8, 0x6b6b73,
        ]),
        light: light([
            0xf2f2f3, 0xffffff, 0xf7f7f8, 0xededef, 0xe2e2e5, 0xcacace, 0x18181b, 0x5f5f66, 0x8a8a92,
        ]),
    },
    Palette {
        id: "abyss",
        name: "Abyss",
        dark: dark([
            0x071114, 0x0e1a1f, 0x142329, 0x1a2c33, 0x1b2d34, 0x2a424b, 0xe3f0f2, 0x8fa9b0, 0x5e7980,
        ]),
        light: light([
            0xe9f1f2, 0xfcfefe, 0xf2f7f8, 0xe4eef0, 0xd5e3e6, 0xb9cfd4, 0x0f1f24, 0x4d666d, 0x7a9299,
        ]),
    },
    Palette {
        id: "ember",
        name: "Ember",
        dark: dark([
            0x110d0b, 0x1a1512, 0x231c18, 0x2c231e, 0x2d241f, 0x40342d, 0xf2e9e4, 0xb3a197, 0x7d6d63,
        ]),
        light: light([
            0xf5efea, 0xfffcfa, 0xfaf5f1, 0xf0e8e1, 0xe6dbd2, 0xd2c2b5, 0x221a15, 0x6b5a50, 0x96847a,
        ]),
    },
];

/// Accent presets offered in settings (`#rrggbb`).
pub const ACCENTS: &[(&str, &str)] = &[
    ("Violet", "#7c6cff"),
    ("Blue", "#4f8cff"),
    ("Cyan", "#22c3e6"),
    ("Teal", "#2dd4bf"),
    ("Green", "#4ade80"),
    ("Amber", "#f5b041"),
    ("Coral", "#ff7a59"),
    ("Pink", "#f472b6"),
];

/// Looks a palette up by id, falling back to the default.
pub fn palette(id: &str) -> &'static Palette {
    PALETTES.iter().find(|p| p.id == id).unwrap_or(&PALETTES[0])
}

pub fn rgb_of(hex: u32) -> Rgb {
    Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

fn channel(c: u8) -> f32 {
    let c = c as f32 / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// WCAG relative luminance, 0..=1.
pub fn luminance(c: Rgb) -> f32 {
    0.2126 * channel(c.0) + 0.7152 * channel(c.1) + 0.0722 * channel(c.2)
}

/// WCAG contrast ratio, 1..=21.
pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// (h 0..360, s 0..1, l 0..1)
pub fn to_hsl(c: Rgb) -> (f32, f32, f32) {
    let r = c.0 as f32 / 255.0;
    let g = c.1 as f32 / 255.0;
    let b = c.2 as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d < f32::EPSILON {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, s, l)
}

pub fn from_hsl(h: f32, s: f32, l: f32) -> Rgb {
    let s = s.clamp(0.0, 1.0);
    let l = l.clamp(0.0, 1.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h.rem_euclid(360.0) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let to = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    Rgb(to(r), to(g), to(b))
}

/// Adjusts `accent` so it reads well as text/lines on `background`:
/// * very grey colours (album art is often grey/brown) get a saturation floor,
///   so the accent still looks like an accent;
/// * lightness is pushed away from the background until the contrast ratio
///   reaches `min_ratio` (3.0 = WCAG for graphics and large text).
///
/// Hue is always preserved.
pub fn readable_accent(accent: Rgb, background: Rgb, min_ratio: f32) -> Rgb {
    let (h, s, mut l) = to_hsl(accent);
    let s = if s < 0.35 { 0.35 + s * 0.5 } else { s };
    let dark_bg = luminance(background) < 0.5;
    let mut c = from_hsl(h, s, l);
    for _ in 0..40 {
        if contrast(c, background) >= min_ratio {
            break;
        }
        l += if dark_bg { 0.02 } else { -0.02 };
        if !(0.0..=1.0).contains(&l) {
            break;
        }
        c = from_hsl(h, s, l);
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsl_roundtrip() {
        for hex in [0x7c6cff, 0x34d399, 0xff7a59, 0x101010, 0xffffff, 0x2dd4bf] {
            let c = rgb_of(hex);
            let (h, s, l) = to_hsl(c);
            let back = from_hsl(h, s, l);
            assert!((back.0 as i32 - c.0 as i32).abs() <= 1, "{hex:06x}");
            assert!((back.1 as i32 - c.1 as i32).abs() <= 1, "{hex:06x}");
            assert!((back.2 as i32 - c.2 as i32).abs() <= 1, "{hex:06x}");
        }
    }

    #[test]
    fn contrast_basics() {
        let r = contrast(Rgb(0, 0, 0), Rgb(255, 255, 255));
        assert!((r - 21.0).abs() < 0.01);
        assert!((contrast(Rgb(9, 9, 9), Rgb(9, 9, 9)) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn dark_album_art_is_lifted_on_dark_backgrounds() {
        for p in PALETTES {
            let bg = rgb_of(p.dark.surface);
            let fixed = readable_accent(Rgb(40, 20, 30), bg, 3.0);
            assert!(contrast(fixed, bg) >= 3.0, "{}", p.id);
            let bg = rgb_of(p.light.surface);
            let fixed = readable_accent(Rgb(250, 240, 120), bg, 3.0);
            assert!(contrast(fixed, bg) >= 3.0, "{}", p.id);
        }
    }

    #[test]
    fn readable_accent_keeps_good_colours() {
        let bg = rgb_of(PALETTES[0].dark.surface);
        let violet = rgb_of(0x7c6cff);
        assert_eq!(
            readable_accent(violet, bg, 3.0),
            from_hsl(to_hsl(violet).0, to_hsl(violet).1, to_hsl(violet).2)
        );
    }

    /// Body text must meet WCAG AA (4.5) and muted text 4.5 on every surface
    /// it is used on; faint text is for captions only, so 2.5.
    #[test]
    fn palettes_meet_contrast_targets() {
        for p in PALETTES {
            for (mode, s) in [("dark", &p.dark), ("light", &p.light)] {
                for surf in [s.background, s.surface, s.surface_raised] {
                    let bg = rgb_of(surf);
                    assert!(contrast(rgb_of(s.text), bg) >= 7.0, "{} {mode} text", p.id);
                    assert!(contrast(rgb_of(s.text_muted), bg) >= 4.5, "{} {mode} muted", p.id);
                    assert!(contrast(rgb_of(s.text_faint), bg) >= 2.5, "{} {mode} faint", p.id);
                }
            }
        }
    }

    #[test]
    fn unknown_palette_falls_back() {
        assert_eq!(palette("nope").id, "midnight");
        assert_eq!(palette("ember").id, "ember");
        assert!(ACCENTS.iter().all(|(_, h)| Rgb::parse_hex(h).is_some()));
    }
}
