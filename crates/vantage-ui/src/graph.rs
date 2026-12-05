//! Canvas-drawn live graphs: smooth area charts with gradient fills, hover
//! crosshair + readout, and compact bar grids. They paint straight to the GPU
//! (no per-point elements), so a few hundred samples cost very little.
//!
//! ```ignore
//! AreaGraph::new(120)
//!     .series(cpu_history.iter().collect(), theme.accent)
//!     .max(100.0)
//!     .format(|v| format!("{v:.0}%"))
//! ```

use std::rc::Rc;

use gpui::{
    App, Bounds, Hsla, IntoElement, ParentElement, Pixels, Point, RenderOnce, SharedString, Styled, TextRun,
    Window, canvas, div, fill, linear_color_stop, linear_gradient, point, prelude::*, px,
};

use crate::prefs::GraphStyle;
use crate::theme::ActiveTheme;

pub type FormatFn = Rc<dyn Fn(f32) -> String>;

#[derive(Clone)]
pub struct Series {
    pub values: Vec<f32>,
    pub color: Hsla,
    pub filled: bool,
    pub label: Option<SharedString>,
}

/// Smooth area/line chart. New samples enter on the right; the x axis spans
/// `capacity` samples so the graph scrolls at a steady speed.
#[derive(Clone, IntoElement)]
pub struct AreaGraph {
    series: Vec<Series>,
    capacity: usize,
    max: Option<f32>,
    grid: bool,
    format: Option<FormatFn>,
    mirror: bool,
    style: Option<GraphStyle>,
}

impl AreaGraph {
    pub fn new(capacity: usize) -> Self {
        Self {
            series: Vec::new(),
            capacity: capacity.max(2),
            max: None,
            grid: true,
            format: None,
            mirror: false,
            style: None,
        }
    }

    /// Adds a filled series.
    pub fn series(mut self, values: Vec<f32>, color: Hsla) -> Self {
        self.series.push(Series { values, color, filled: true, label: None });
        self
    }

    /// Adds a series with a label shown in the hover readout.
    pub fn labeled(mut self, label: impl Into<SharedString>, values: Vec<f32>, color: Hsla) -> Self {
        self.series.push(Series { values, color, filled: true, label: Some(label.into()) });
        self
    }

    /// Adds a line-only series (no fill).
    pub fn line(mut self, values: Vec<f32>, color: Hsla) -> Self {
        self.series.push(Series { values, color, filled: false, label: None });
        self
    }

    /// Fixed y-axis maximum. Without it the graph auto-scales to the data.
    pub fn max(mut self, max: f32) -> Self {
        self.max = Some(max);
        self
    }

    pub fn grid(mut self, grid: bool) -> Self {
        self.grid = grid;
        self
    }

    /// Hover readout formatter, e.g. `|v| format!("{v:.0}%")`.
    pub fn format(mut self, f: impl Fn(f32) -> String + 'static) -> Self {
        self.format = Some(Rc::new(f));
        self
    }

    /// Pins the drawing style. Without it the user's setting
    /// (`theme.graph_style`) is used, which is almost always what you want.
    pub fn style(mut self, style: GraphStyle) -> Self {
        self.style = Some(style);
        self
    }

    /// Draws the second series downward from the middle (upload/download style).
    pub fn mirrored(mut self) -> Self {
        self.mirror = true;
        self
    }
}

impl RenderOnce for AreaGraph {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        div()
            .size_full()
            .min_h(px(16.))
            // Repaint on mouse move so the hover crosshair follows the pointer.
            .on_mouse_move(|_, window, _| window.refresh())
            .child(
                canvas(|_, _, _| {}, move |bounds, _, window, cx| paint_area(&self, bounds, window, cx))
                    .size_full(),
            )
    }
}

fn paint_area(g: &AreaGraph, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let theme = cx.theme().clone();
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w < 2.0 || h < 2.0 {
        return;
    }

    let data_max = g.series.iter().flat_map(|s| s.values.iter().copied()).fold(0.0f32, f32::max);
    // Auto-scale with headroom, rounded so the scale doesn't flicker.
    let max = g.max.unwrap_or_else(|| nice_ceiling(data_max * 1.15)).max(f32::EPSILON);

    if g.grid {
        for i in 1..4 {
            let y = bounds.origin.y + bounds.size.height * (i as f32 / 4.0);
            window.paint_quad(fill(
                Bounds::new(point(bounds.origin.x, y), gpui::size(bounds.size.width, px(1.))),
                theme.border.opacity(0.45),
            ));
        }
    }

    let step = w / (g.capacity - 1) as f32;
    let half = h / 2.0;
    for (si, s) in g.series.iter().enumerate() {
        if s.values.len() < 2 {
            continue;
        }
        let down = g.mirror && si == 1;
        let (base_y, span) = if g.mirror { (half, half) } else { (h, h) };
        let n = s.values.len().min(g.capacity);
        let vals = &s.values[s.values.len() - n..];
        let x0 = w - step * (n - 1) as f32;
        let pts: Vec<Point<Pixels>> = vals
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let f = (v / max).clamp(0.0, 1.0);
                let y = if down { base_y + f * span } else { base_y - f * span };
                bounds.origin + point(px(x0 + step * i as f32), px(y))
            })
            .collect();

        let style = g.style.unwrap_or(theme.graph_style);
        let base = |x: Pixels| point(x, bounds.origin.y + px(base_y));
        if style == GraphStyle::Bars {
            let bw = (step * 0.7).max(1.0);
            let last = pts.len() - 1;
            for (i, p) in pts.iter().enumerate() {
                let top = if down { bounds.origin.y + px(base_y) } else { p.y };
                let bh = if down { p.y - top } else { bounds.origin.y + px(base_y) - p.y };
                if bh <= px(0.) {
                    continue;
                }
                let color = if i == last { s.color } else { s.color.opacity(0.55) };
                window.paint_quad(fill(Bounds::new(point(p.x - px(bw), top), gpui::size(px(bw), bh)), color));
            }
            continue;
        }
        let smooth = style != GraphStyle::Linear;
        if s.filled && style != GraphStyle::Line {
            let mut b = gpui::PathBuilder::fill();
            b.move_to(base(pts[0].x));
            b.line_to(pts[0]);
            trace(&mut b, &pts, smooth);
            b.line_to(base(pts[pts.len() - 1].x));
            b.close();
            if let Ok(path) = b.build() {
                let (top, bottom) = (s.color.opacity(0.32), s.color.opacity(0.02));
                let (a, z) = if down { (bottom, top) } else { (top, bottom) };
                window.paint_path(
                    path,
                    linear_gradient(180., linear_color_stop(a, 0.0), linear_color_stop(z, 1.0)),
                );
            }
        }
        let mut b = gpui::PathBuilder::stroke(px(if style == GraphStyle::Line { 1.75 } else { 1.5 }));
        b.move_to(pts[0]);
        trace(&mut b, &pts, smooth);
        if let Ok(path) = b.build() {
            window.paint_path(path, s.color);
        }
        // "Now" marker on the newest sample of the primary series.
        if si == 0 {
            let p = pts[pts.len() - 1];
            let r = px(2.5);
            window.paint_quad(
                fill(Bounds::new(point(p.x - r * 2.0, p.y - r), gpui::size(r * 2.0, r * 2.0)), s.color)
                    .corner_radii(r),
            );
        }
    }

    // Hover crosshair + readout.
    let mouse = window.mouse_position();
    if bounds.contains(&mouse) {
        let rel = f32::from(mouse.x - bounds.origin.x);
        let from_right = ((w - rel) / step).round() as usize; // samples back from newest
        window.paint_quad(fill(
            Bounds::new(point(mouse.x, bounds.origin.y), gpui::size(px(1.), bounds.size.height)),
            theme.text_faint.opacity(0.6),
        ));
        let mut parts = Vec::new();
        for s in &g.series {
            if from_right < s.values.len() {
                let v = s.values[s.values.len() - 1 - from_right];
                let txt = g.format.as_ref().map(|f| f(v)).unwrap_or_else(|| format!("{v:.1}"));
                parts.push(match &s.label {
                    Some(l) => format!("{l} {txt}"),
                    None => txt,
                });
            }
        }
        if !parts.is_empty() {
            let secs = from_right; // callers sample ~1 Hz; label as "-Ns" for context
            let text =
                if secs == 0 { parts.join("  ") } else { format!("{}  ·  -{secs}", parts.join("  ")) };
            paint_label(&text, bounds, mouse, window, cx);
        }
    }
}

fn trace(b: &mut gpui::PathBuilder, pts: &[Point<Pixels>], smooth: bool) {
    if smooth {
        smooth_through(b, pts);
    } else {
        for p in &pts[1..] {
            b.line_to(*p);
        }
    }
}

/// Quadratic smoothing through midpoints: cheap and never overshoots much.
fn smooth_through(b: &mut gpui::PathBuilder, pts: &[Point<Pixels>]) {
    for i in 1..pts.len() {
        let prev = pts[i - 1];
        let cur = pts[i];
        let mid = point((prev.x + cur.x) / 2.0, (prev.y + cur.y) / 2.0);
        b.curve_to(mid, prev);
        if i == pts.len() - 1 {
            b.line_to(cur);
        }
    }
}

fn paint_label(text: &str, bounds: Bounds<Pixels>, mouse: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let theme = cx.theme().clone();
    let size = theme.metrics().text_xs;
    let mut font = window.text_style().font();
    font.family = theme.mono_font_family.clone();
    let run = TextRun {
        len: text.len(),
        font,
        color: theme.text,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window.text_system().shape_line(SharedString::from(text.to_string()), size, &[run], None);
    let pad = px(4.);
    let lw = line.width + pad * 2.0;
    let lh = size + pad * 2.0;
    let mut x = mouse.x + px(8.);
    if x + lw > bounds.origin.x + bounds.size.width {
        x = mouse.x - lw - px(8.);
    }
    let y = bounds.origin.y + px(2.);
    window.paint_quad(
        fill(Bounds::new(point(x, y), gpui::size(lw, lh)), theme.surface_raised.opacity(0.95))
            .corner_radii(px(4.)),
    );
    let _ = line.paint(point(x + pad, y + pad), size, window, cx);
}

/// Rounds up to 1/2/5 × 10^n so auto-scaled axes look tidy and stable.
pub fn nice_ceiling(v: f32) -> f32 {
    if v <= 0.0 || !v.is_finite() {
        return 1.0;
    }
    let mag = 10f32.powf(v.log10().floor());
    for m in [1.0, 2.0, 5.0, 10.0] {
        if v <= m * mag {
            return m * mag;
        }
    }
    10.0 * mag
}

/// A grid of thin vertical bars, one per value (0..=1), e.g. per-core load.
/// Colours shift toward warn/bad as load rises.
#[derive(Clone, IntoElement)]
pub struct BarGrid {
    values: Vec<f32>,
}

impl BarGrid {
    pub fn new(values: Vec<f32>) -> Self {
        Self { values }
    }
}

impl RenderOnce for BarGrid {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                let theme = cx.theme().clone();
                let n = self.values.len().max(1) as f32;
                let gap = px(2.);
                let bw = (bounds.size.width - gap * (n - 1.0)) / n;
                for (i, v) in self.values.iter().enumerate() {
                    let v = v.clamp(0.0, 1.0);
                    let x = bounds.origin.x + (bw + gap) * i as f32;
                    window.paint_quad(
                        fill(
                            Bounds::new(point(x, bounds.origin.y), gpui::size(bw, bounds.size.height)),
                            theme.surface_hover,
                        )
                        .corner_radii(px(2.)),
                    );
                    let bh = bounds.size.height * v.max(0.02);
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                point(x, bounds.origin.y + bounds.size.height - bh),
                                gpui::size(bw, bh),
                            ),
                            theme.load_color(v),
                        )
                        .corner_radii(px(2.)),
                    );
                }
            },
        )
        .size_full()
    }
}

#[cfg(test)]
mod tests {
    use super::nice_ceiling;

    #[test]
    fn nice_ceilings() {
        assert_eq!(nice_ceiling(0.0), 1.0);
        assert_eq!(nice_ceiling(7.3), 10.0);
        assert_eq!(nice_ceiling(130.0), 200.0);
        assert_eq!(nice_ceiling(450.0), 500.0);
    }
}
