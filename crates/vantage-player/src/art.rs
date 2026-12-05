//! Accent colour extraction from album art.
//!
//! Picks the most prominent *colourful* hue (weighted by saturation and
//! brightness, so a small vivid area can beat a large grey one), then nudges
//! it into a lightness/saturation band that reads well as a UI accent on
//! both dark and light themes. Greyscale art yields `None`, letting the
//! theme fall back to the user's configured accent.

use std::path::Path;

use vantage_core::bus::Rgb;

const HUE_BINS: usize = 36;

pub fn accent_from_file(path: &Path) -> Option<Rgb> {
    let img = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?;
    let small = img.thumbnail(48, 48).to_rgb8();
    let pixels: Vec<[u8; 3]> = small.pixels().map(|p| p.0).collect();
    accent_from_pixels(&pixels)
}

pub fn accent_from_pixels(pixels: &[[u8; 3]]) -> Option<Rgb> {
    let mut weight = [0f32; HUE_BINS];
    let mut sums = [[0f32; 3]; HUE_BINS];
    for &[r, g, b] in pixels {
        let (h, s, l) = rgb_to_hsl(r, g, b);
        // Chroma-ish weight: ignore greys, near-black and near-white.
        if s < 0.25 || !(0.12..=0.92).contains(&l) {
            continue;
        }
        let w = s * (1.0 - (l - 0.5).abs() * 2.0).max(0.1);
        let bin = ((h / 360.0) * HUE_BINS as f32) as usize % HUE_BINS;
        weight[bin] += w;
        for (acc, c) in sums[bin].iter_mut().zip([r, g, b]) {
            *acc += c as f32 * w;
        }
    }
    // Smooth neighbouring bins so a hue split across two bins still wins.
    let score =
        |i: usize| weight[(i + HUE_BINS - 1) % HUE_BINS] * 0.5 + weight[i] + weight[(i + 1) % HUE_BINS] * 0.5;
    let best = (0..HUE_BINS).max_by(|&a, &b| score(a).total_cmp(&score(b)))?;
    let total: f32 = weight.iter().sum();
    // Require a meaningful share of colourful pixels.
    if weight[best] <= 0.0 || total < pixels.len() as f32 * 0.02 {
        return None;
    }
    let w = weight[best];
    let avg = sums[best].map(|c| (c / w).round().clamp(0.0, 255.0) as u8);
    let (h, s, l) = rgb_to_hsl(avg[0], avg[1], avg[2]);
    let (r, g, b) = hsl_to_rgb(h, s.clamp(0.55, 0.9), l.clamp(0.52, 0.68));
    Some(Rgb(r, g, b))
}

/// h in 0..360, s and l in 0..=1.
pub fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let (r, g, b) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d < 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        60.0 * (((g - b) / d) % 6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    ((h + 360.0) % 360.0, s.clamp(0.0, 1.0), l)
}

pub fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (u8, u8, u8) {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = (h % 360.0) / 60.0;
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
    let f = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    (f(r), f(g), f(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greyscale_has_no_accent() {
        let px: Vec<[u8; 3]> = (0..=255).map(|v| [v as u8; 3]).collect();
        assert_eq!(accent_from_pixels(&px), None);
    }

    #[test]
    fn small_vivid_area_beats_large_grey() {
        let mut px = vec![[90u8, 90, 95]; 900];
        px.extend(vec![[20u8, 60, 220]; 100]); // blue
        let Rgb(r, g, b) = accent_from_pixels(&px).unwrap();
        assert!(b > r && b > g, "expected blue, got {r},{g},{b}");
    }

    #[test]
    fn dominant_hue_wins_and_is_readable() {
        let mut px = vec![[200u8, 30, 30]; 600]; // red
        px.extend(vec![[30u8, 180, 40]; 300]); // green
        let Rgb(r, g, b) = accent_from_pixels(&px).unwrap();
        assert!(r > g && r > b);
        let (_, _, l) = rgb_to_hsl(r, g, b);
        assert!((0.5..=0.7).contains(&l));
    }

    #[test]
    fn hsl_roundtrip() {
        for c in [(255u8, 0u8, 0u8), (12, 200, 99), (124, 108, 255), (0, 0, 0)] {
            let (h, s, l) = rgb_to_hsl(c.0, c.1, c.2);
            let back = hsl_to_rgb(h, s, l);
            assert!((back.0 as i32 - c.0 as i32).abs() <= 1, "{c:?} -> {back:?}");
            assert!((back.1 as i32 - c.1 as i32).abs() <= 1, "{c:?} -> {back:?}");
            assert!((back.2 as i32 - c.2 as i32).abs() <= 1, "{c:?} -> {back:?}");
        }
    }
}
