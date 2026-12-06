//! Visualiser drawing. One view type renders every style; panels differ only
//! in their default style and whether they're compact.

use std::time::Instant;

use gpui::{
    Bounds, Context, Entity, Hsla, IntoElement, ParentElement, PathBuilder, Pixels, Point, Render,
    SharedString, Styled, Window, canvas, div, fill, linear_color_stop, linear_gradient, point, prelude::*,
    px, size,
};
use vantage_core::bus::Rgb;
use vantage_core::config::ThemeMode;
use vantage_ui::widgets::{chip, is_compact, tooltip, unavailable};
use vantage_ui::{ActiveTheme, Theme};

use crate::capture::CaptureStatus;
use crate::settings::{Gradient, Style};
use crate::{AudioStore, PANEL_SPECTRUM};

/// A visualiser panel. Create with [`VisualizerView::new`]; the mini-player
/// can get a compact one through `PanelRegistry::get(cx, "audio.compact")`.
pub struct VisualizerView {
    store: Entity<AudioStore>,
    panel_id: SharedString,
    default_style: Option<Style>,
    compact: bool,
    hovered: bool,
    peaks: Vec<f32>,
    last_paint: Instant,
}

impl VisualizerView {
    /// `default_style`: the panel's style before the user picks one (`None` =
    /// the module-wide `style` setting). `compact`: no controls, fewer bars.
    pub fn new(
        store: Entity<AudioStore>,
        panel_id: impl Into<SharedString>,
        default_style: Option<Style>,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self {
            store,
            panel_id: panel_id.into(),
            default_style,
            compact,
            hovered: false,
            peaks: Vec::new(),
            last_paint: Instant::now(),
        }
    }

    fn style(&self, cx: &gpui::App) -> Style {
        let s = &self.store.read(cx).settings;
        let fallback = self.default_style.unwrap_or(s.style);
        s.style_for(&self.panel_id, fallback)
    }

    fn update_peaks(&mut self, bars: &[f32], active: bool) {
        let dt = self.last_paint.elapsed().as_secs_f32().min(0.25);
        self.last_paint = Instant::now();
        if self.peaks.len() != bars.len() || !active {
            self.peaks = bars.to_vec();
            return;
        }
        for (p, &b) in self.peaks.iter_mut().zip(bars) {
            *p = if b >= *p { b } else { (*p - dt * 0.6).max(b) };
        }
    }
}

impl Render for VisualizerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let m = t.metrics();
        let store = self.store.read(cx);
        let status = store.status.clone();
        let settings = store.settings.clone();
        let frame = store.frame.clone();
        let bar_hz = store.bar_hz.clone();
        let style = self.style(cx);

        if let CaptureStatus::Unavailable(_) | CaptureStatus::Disabled = status {
            if self.compact {
                return div().size_full().into_any_element();
            }
            return unavailable(status.describe(), cx).into_any_element();
        }

        let mut bars = frame.bars.clone();
        if self.compact && bars.len() > 24 {
            bars = downsample_max(&bars, 24);
        }
        self.update_peaks(&bars, frame.active);
        let peaks =
            if settings.peaks && matches!(style, Style::Bars) { self.peaks.clone() } else { Vec::new() };
        let colors = gradient_colors(settings.gradient, &settings.custom_gradient, &t);
        let pulse = if t.audio_reactive { frame.pulse } else { 0.0 };
        let idle = !frame.active;
        let waveform = frame.waveform.clone();
        let compact_view = self.compact;
        let idle_bars = if bars.is_empty() { settings.bars } else { bars.len() };

        let art = canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                let t = cx.theme().clone();
                let compact = compact_view || is_compact(bounds.size.width, bounds.size.height);
                let p = Paint { bounds, colors: &colors, theme: &t, pulse, compact };
                if !compact && pulse > 0.01 {
                    p.glow(window);
                }
                if idle && bars.iter().all(|v| *v <= 0.0) && style != Style::Scope {
                    // Rest where the active style draws from: centre line for
                    // mirrored styles, bottom edge for the others.
                    let centered = matches!(style, Style::Mirrored | Style::Packet);
                    p.idle(window, idle_bars.clamp(8, if compact { 24 } else { 96 }), centered);
                    return;
                }
                match style {
                    Style::Bars => p.bars(window, &bars, &peaks),
                    Style::Mirrored => p.mirrored(window, &bars),
                    Style::Curve => p.curve(window, &bars),
                    Style::Packet => p.packet(window, &bars),
                    Style::Scope => p.scope(window, &waveform),
                }
            },
        )
        .size_full();

        let mut root =
            div().id(SharedString::from(format!("viz-{}", self.panel_id))).relative().size_full().child(art);
        if self.compact {
            return root.into_any_element();
        }

        root = root.on_hover(cx.listener(|this, hovered: &bool, _, cx| {
            this.hovered = *hovered;
            cx.notify();
        }));

        if self.hovered {
            let panel_id = self.panel_id.to_string();
            let pid = panel_id.clone();
            let freq_label = |hz: Option<&f32>| hz.map(|h| format_hz(*h)).unwrap_or_default();
            let low = freq_label(bar_hz.first());
            let high = freq_label(bar_hz.last());
            let sens = if settings.auto_sensitivity {
                format!("auto ×{:.2}", settings.sensitivity)
            } else {
                format!("×{:.2}", settings.sensitivity)
            };
            let button = |id: &'static str, label: SharedString, tip: &'static str| {
                div()
                    .id(id)
                    .tooltip(tooltip(tip))
                    .cursor_pointer()
                    .px(px(6.))
                    .py(px(1.))
                    .rounded(m.radius_small)
                    .bg(t.surface_raised.opacity(0.9))
                    .border_1()
                    .border_color(t.border)
                    .text_size(m.text_xs)
                    .text_color(t.text_muted)
                    .hover(|s| s.text_color(t.text).bg(t.surface_hover))
                    .child(label)
            };
            let controls = div()
                .absolute()
                .top(px(2.))
                .right(px(2.))
                .flex()
                .gap(px(4.))
                .child(button("viz-style", style.label().into(), "Visual style").on_click(move |_, _, cx| {
                    let pid = pid.clone();
                    AudioStore::update_settings(cx, |s| {
                        let cur = s.style_for(&pid, if pid == PANEL_SPECTRUM { s.style } else { style });
                        s.styles.insert(pid.clone(), cur.next());
                    });
                }))
                .when(style != Style::Scope, |d| {
                    d.child(
                        button("viz-palette", settings.gradient.label().into(), "Colour gradient").on_click(
                            |_, _, cx| {
                                AudioStore::update_settings(cx, |s| s.gradient = s.gradient.next());
                            },
                        ),
                    )
                })
                .child(button("viz-sens-down", "−".into(), "Less sensitive").on_click(|_, _, cx| {
                    AudioStore::update_settings(cx, |s| s.sensitivity = (s.sensitivity / 1.25).max(0.05));
                }))
                .child(button("viz-sens-up", "+".into(), "More sensitive").on_click(|_, _, cx| {
                    AudioStore::update_settings(cx, |s| s.sensitivity = (s.sensitivity * 1.25).min(20.0));
                }))
                .child(
                    button(
                        "viz-auto",
                        if settings.auto_sensitivity { "Auto" } else { "Fixed" }.into(),
                        "Automatic sensitivity follows the loudness",
                    )
                    .on_click(|_, _, cx| {
                        AudioStore::update_settings(cx, |s| s.auto_sensitivity = !s.auto_sensitivity)
                    }),
                );
            let info = div()
                .absolute()
                .bottom(px(2.))
                .left(px(4.))
                .right(px(4.))
                .flex()
                .justify_between()
                .items_center()
                .gap_2()
                .child(chip(if style == Style::Scope { "time".to_string() } else { low }, t.text_muted, cx))
                .child(chip(format!("{} · {sens}", status.describe()), t.text_faint, cx))
                .child(chip(
                    if style == Style::Scope { "25 ms".to_string() } else { high },
                    t.text_muted,
                    cx,
                ));
            root = root.child(controls).child(info);
        }
        root.into_any_element()
    }
}

/// Everything a style needs to paint.
struct Paint<'a> {
    bounds: Bounds<Pixels>,
    colors: &'a [Hsla],
    theme: &'a Theme,
    pulse: f32,
    compact: bool,
}

impl Paint<'_> {
    fn color_at(&self, f: f32) -> Hsla {
        let c = sample_gradient(self.colors, f);
        // Brighten a touch on the beat.
        let lift = if self.theme.mode == ThemeMode::Dark { 0.08 } else { -0.06 };
        Hsla { l: (c.l + self.pulse * lift).clamp(0.08, 0.92), ..c }
    }

    fn gap(&self, n: usize) -> Pixels {
        let per = self.bounds.size.width / n.max(1) as f32;
        if per < px(4.) {
            px(0.)
        } else if per < px(8.) || self.compact {
            px(1.5)
        } else {
            px(2.5)
        }
    }

    fn glow(&self, window: &mut Window) {
        let b = self.bounds;
        let h = b.size.height * 0.6;
        let c = self.color_at(0.3);
        window.paint_quad(fill(
            Bounds::new(point(b.origin.x, b.origin.y + b.size.height - h), size(b.size.width, h)),
            linear_gradient(
                180.,
                linear_color_stop(c.opacity(0.0), 0.0),
                linear_color_stop(c.opacity(0.10 * self.pulse), 1.0),
            ),
        ));
    }

    fn idle(&self, window: &mut Window, n: usize, centered: bool) {
        let b = self.bounds;
        let gap = self.gap(n);
        let bw = ((b.size.width - gap * (n as f32 - 1.0)) / n as f32).max(px(1.));
        // Resting bars: short stubs in the gradient colours, so a silent
        // visualiser still reads as a visualiser instead of a text message.
        let h = px(3.);
        let y =
            if centered { b.origin.y + (b.size.height - h) / 2.0 } else { b.origin.y + b.size.height - h };
        let corners = if centered {
            gpui::Corners::all(px(1.))
        } else {
            gpui::Corners { top_left: px(1.), top_right: px(1.), ..Default::default() }
        };
        for i in 0..n {
            let x = b.origin.x + (bw + gap) * i as f32;
            let c = self.color_at(i as f32 / (n - 1).max(1) as f32);
            window.paint_quad(
                fill(Bounds::new(point(x, y), size(bw, h)), c.opacity(0.45)).corner_radii(corners),
            );
        }
    }

    fn bars(&self, window: &mut Window, bars: &[f32], peaks: &[f32]) {
        let b = self.bounds;
        let n = bars.len().max(1);
        let gap = self.gap(n);
        let bw = ((b.size.width - gap * (n as f32 - 1.0)) / n as f32).max(px(1.));
        let radius = (bw / 2.0).min(px(3.));
        let bottom = b.origin.y + b.size.height;
        for (i, v) in bars.iter().enumerate() {
            let c = self.color_at(i as f32 / (n - 1).max(1) as f32);
            let x = b.origin.x + (bw + gap) * i as f32;
            let h = (b.size.height * v.clamp(0.0, 1.0)).max(px(2.));
            window.paint_quad(
                fill(
                    Bounds::new(point(x, bottom - h), size(bw, h)),
                    linear_gradient(180., linear_color_stop(c, 0.0), linear_color_stop(c.opacity(0.35), 1.0)),
                )
                .corner_radii(gpui::Corners {
                    top_left: radius,
                    top_right: radius,
                    ..Default::default()
                }),
            );
            if let Some(p) = peaks.get(i).filter(|p| **p > v + 0.02) {
                let y = bottom - b.size.height * p.clamp(0.0, 1.0);
                window.paint_quad(
                    fill(Bounds::new(point(x, y), size(bw, px(2.))), c.opacity(0.9)).corner_radii(px(1.)),
                );
            }
        }
    }

    fn mirrored(&self, window: &mut Window, bars: &[f32]) {
        let b = self.bounds;
        let n = bars.len().max(1);
        let gap = self.gap(n);
        let bw = ((b.size.width - gap * (n as f32 - 1.0)) / n as f32).max(px(1.));
        let mid = b.origin.y + b.size.height / 2.0;
        let radius = (bw / 2.0).min(px(3.));
        for (i, v) in bars.iter().enumerate() {
            let c = self.color_at(i as f32 / (n - 1).max(1) as f32);
            let x = b.origin.x + (bw + gap) * i as f32;
            let h = (b.size.height / 2.0 * v.clamp(0.0, 1.0)).max(px(1.));
            window.paint_quad(
                fill(
                    Bounds::new(point(x, mid - h), size(bw, h * 2.0)),
                    linear_gradient(180., linear_color_stop(c, 0.0), linear_color_stop(c.opacity(0.55), 1.0)),
                )
                .corner_radii(radius),
            );
        }
    }

    fn curve(&self, window: &mut Window, bars: &[f32]) {
        let b = self.bounds;
        if bars.len() < 2 {
            return self.bars(window, bars, &[]);
        }
        let bottom = b.origin.y + b.size.height;
        let pts: Vec<Point<Pixels>> = bars
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let x = b.origin.x + b.size.width * (i as f32 / (bars.len() - 1) as f32);
                point(x, bottom - (b.size.height - px(2.)) * v.clamp(0.0, 1.0) - px(1.))
            })
            .collect();
        let (c0, c1) = (self.color_at(0.0), self.color_at(1.0));

        let mut fill_path = PathBuilder::fill();
        fill_path.move_to(point(b.origin.x, bottom));
        fill_path.line_to(pts[0]);
        smooth_through(&mut fill_path, &pts);
        fill_path.line_to(point(b.origin.x + b.size.width, bottom));
        fill_path.close();
        if let Ok(path) = fill_path.build() {
            window.paint_path(
                path,
                linear_gradient(
                    90.,
                    linear_color_stop(c0.opacity(0.45), 0.0),
                    linear_color_stop(c1.opacity(0.45), 1.0),
                ),
            );
        }
        let mut line = PathBuilder::stroke(px(if self.compact { 1.5 } else { 2. }));
        line.move_to(pts[0]);
        smooth_through(&mut line, &pts);
        if let Ok(path) = line.build() {
            window.paint_path(
                path,
                linear_gradient(90., linear_color_stop(c0, 0.0), linear_color_stop(c1, 1.0)),
            );
        }
    }

    /// Bass in the centre, treble towards both edges, mirrored vertically and
    /// tapered at the edges: a wave packet.
    fn packet(&self, window: &mut Window, bars: &[f32]) {
        let b = self.bounds;
        let n = bars.len();
        if n < 2 {
            return;
        }
        let mid_y = b.origin.y + b.size.height / 2.0;
        let half_h = b.size.height / 2.0 - px(1.);
        let cols = ((b.size.width / px(if self.compact { 4. } else { 5. })) as usize).clamp(8, 160) | 1;
        let center = cols / 2;
        // Envelope value per column.
        let env: Vec<f32> = (0..cols)
            .map(|c| {
                let d = c.abs_diff(center) as f32 / center.max(1) as f32; // 0 centre → 1 edge
                let v = interp(bars, d * (n - 1) as f32);
                let taper = 0.5 + 0.5 * (std::f32::consts::PI * d).cos();
                v.clamp(0.0, 1.0) * (0.25 + 0.75 * taper)
            })
            .collect();
        let x_at = |c: usize| b.origin.x + b.size.width * (c as f32 + 0.5) / cols as f32;

        // Soft filled envelope, painted as two halves so the colour runs from
        // the centre (bass colour) out to both edges (treble colour).
        let (c_in, c_out) = (self.color_at(0.0), self.color_at(1.0));
        for (range, flip) in
            [((0..=center).collect::<Vec<_>>(), true), ((center..cols).collect::<Vec<_>>(), false)]
        {
            let top: Vec<Point<Pixels>> =
                range.iter().map(|&c| point(x_at(c), mid_y - half_h * env[c])).collect();
            let mut path = PathBuilder::fill();
            path.move_to(point(top[0].x, mid_y));
            for p in &top {
                path.line_to(*p);
            }
            for p in top.iter().rev() {
                path.line_to(point(p.x, mid_y + (mid_y - p.y)));
            }
            path.close();
            let (a, z) = if flip { (c_out, c_in) } else { (c_in, c_out) };
            if let Ok(path) = path.build() {
                window.paint_path(
                    path,
                    linear_gradient(
                        90.,
                        linear_color_stop(a.opacity(0.18), 0.0),
                        linear_color_stop(z.opacity(0.18), 1.0),
                    ),
                );
            }
        }
        // The "carrier": thin mirrored lines inside the envelope.
        let lw = (b.size.width / cols as f32 * 0.45).max(px(1.));
        for (c, e) in env.iter().enumerate() {
            let h = (half_h * *e).max(px(0.5));
            let col = self.color_at(c.abs_diff(center) as f32 / center.max(1) as f32);
            window.paint_quad(
                fill(
                    Bounds::new(point(x_at(c) - lw / 2.0, mid_y - h), size(lw, h * 2.0)),
                    linear_gradient(
                        180.,
                        linear_color_stop(col.opacity(0.4), 0.0),
                        linear_color_stop(col, 0.5),
                    ),
                )
                .corner_radii(lw / 2.0),
            );
        }
    }

    fn scope(&self, window: &mut Window, wave: &[f32]) {
        let b = self.bounds;
        let mid = b.origin.y + b.size.height / 2.0;
        window.paint_quad(fill(
            Bounds::new(point(b.origin.x, mid), size(b.size.width, px(1.))),
            self.theme.border.opacity(0.6),
        ));
        if wave.len() < 2 {
            return;
        }
        let amp = b.size.height / 2.0 - px(2.);
        let pts: Vec<Point<Pixels>> = wave
            .iter()
            .enumerate()
            .map(|(i, s)| {
                point(b.origin.x + b.size.width * (i as f32 / (wave.len() - 1) as f32), mid - amp * *s)
            })
            .collect();
        let (c0, c1) = (self.color_at(0.0), self.color_at(1.0));
        for (width, alpha) in [(px(5.), 0.18), (px(1.6), 1.0)] {
            if self.compact && alpha < 1.0 {
                continue;
            }
            let mut path = PathBuilder::stroke(width);
            path.move_to(pts[0]);
            for p in &pts[1..] {
                path.line_to(*p);
            }
            if let Ok(path) = path.build() {
                window.paint_path(
                    path,
                    linear_gradient(
                        90.,
                        linear_color_stop(c0.opacity(alpha), 0.0),
                        linear_color_stop(c1.opacity(alpha), 1.0),
                    ),
                );
            }
        }
    }
}

/// Quadratic smoothing through `pts` (the path must already be at `pts[0]`).
fn smooth_through(path: &mut PathBuilder, pts: &[Point<Pixels>]) {
    for w in pts.windows(2) {
        let mid = point((w[0].x + w[1].x) / 2.0, (w[0].y + w[1].y) / 2.0);
        path.curve_to(mid, w[0]);
    }
    if let Some(last) = pts.last() {
        path.line_to(*last);
    }
}

fn interp(v: &[f32], x: f32) -> f32 {
    let i = (x.max(0.0).floor() as usize).min(v.len().saturating_sub(1));
    let f = x - i as f32;
    match (v.get(i), v.get(i + 1)) {
        (Some(a), Some(b)) => a + (b - a) * f,
        (Some(a), None) => *a,
        _ => 0.0,
    }
}

/// Groups bars into `n` buckets, keeping each bucket's maximum.
pub fn downsample_max(bars: &[f32], n: usize) -> Vec<f32> {
    if bars.len() <= n || n == 0 {
        return bars.to_vec();
    }
    (0..n)
        .map(|i| {
            let a = i * bars.len() / n;
            let b = ((i + 1) * bars.len() / n).max(a + 1);
            bars[a..b].iter().copied().fold(0.0, f32::max)
        })
        .collect()
}

pub fn format_hz(hz: f32) -> String {
    if hz >= 10_000.0 {
        format!("{:.0} kHz", hz / 1000.0)
    } else if hz >= 1000.0 {
        format!("{:.1} kHz", hz / 1000.0)
    } else {
        format!("{hz:.0} Hz")
    }
}

fn hex(h: u32) -> Hsla {
    gpui::rgb(h).into()
}

/// Gradient stops (low → high frequency).
pub fn gradient_colors(p: Gradient, custom: &[String], t: &Theme) -> Vec<Hsla> {
    match p {
        Gradient::Accent => {
            // Analogous ramp around the (possibly album-art) accent.
            let a = t.accent;
            vec![rotate(a, -0.09), a, rotate(a, 0.10)]
        }
        Gradient::Aurora => vec![hex(0x22d3ee), hex(0x34d399), hex(0x7c6cff), hex(0xc084fc)],
        Gradient::Sunset => vec![hex(0xfbbf24), hex(0xfb7185), hex(0xc026d3)],
        Gradient::Ocean => vec![hex(0x2563eb), hex(0x0ea5e9), hex(0x22d3ee), hex(0x5eead4)],
        Gradient::Ember => vec![hex(0xef4444), hex(0xf97316), hex(0xfde047)],
        Gradient::Mono => vec![t.text_muted, t.text],
        Gradient::Custom => {
            let v: Vec<Hsla> =
                custom.iter().filter_map(|s| Rgb::parse_hex(s)).map(|c| hex(c.to_u32())).collect();
            if v.is_empty() { gradient_colors(Gradient::Accent, &[], t) } else { v }
        }
    }
}

fn rotate(c: Hsla, by: f32) -> Hsla {
    Hsla { h: (c.h + by).rem_euclid(1.0), ..c }
}

/// Colour at `f` (0..=1) along evenly spaced stops, interpolated in RGB.
pub fn sample_gradient(stops: &[Hsla], f: f32) -> Hsla {
    match stops.len() {
        0 => gpui::white(),
        1 => stops[0],
        n => {
            let x = f.clamp(0.0, 1.0) * (n - 1) as f32;
            let i = (x.floor() as usize).min(n - 2);
            let k = x - i as f32;
            let (a, b) = (stops[i].to_rgb(), stops[i + 1].to_rgb());
            gpui::Rgba {
                r: a.r + (b.r - a.r) * k,
                g: a.g + (b.g - a.g) * k,
                b: a.b + (b.b - a.b) * k,
                a: a.a + (b.a - a.a) * k,
            }
            .into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downsample_keeps_peaks() {
        let v: Vec<f32> = (0..48).map(|i| if i == 47 { 1.0 } else { 0.1 }).collect();
        let d = downsample_max(&v, 24);
        assert_eq!(d.len(), 24);
        assert_eq!(d[23], 1.0);
        assert_eq!(downsample_max(&v[..10], 24).len(), 10);
    }

    #[test]
    fn gradient_endpoints_and_middle() {
        let stops = [hex(0x000000), hex(0xffffff)];
        let a = sample_gradient(&stops, 0.0).to_rgb();
        let z = sample_gradient(&stops, 1.0).to_rgb();
        let m = sample_gradient(&stops, 0.5).to_rgb();
        assert!(a.r < 0.01 && z.r > 0.99 && (m.r - 0.5).abs() < 0.02);
    }

    #[test]
    fn hz_labels() {
        assert_eq!(format_hz(30.0), "30 Hz");
        assert!(format_hz(16_000.0).starts_with("16"));
    }
}
